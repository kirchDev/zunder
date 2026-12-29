//! Inspect the shell syntax emitted by the installer generator, including
//! branches that the host platform and the signed test release cannot take.
use std::{
    collections::{BTreeMap, BTreeSet},
    str::Chars,
};
use zunder_registry::Evidence;

pub fn shell_reads(script: &str) -> Evidence {
    let code = commands(&mut script.chars(), None);
    let mut evidence = Evidence::default();
    Scope::default().inspect(&code, &mut evidence);
    evidence
}

fn identifier(text: &str) -> &str {
    if !text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return "";
    }
    let end = text
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(text.len());
    &text[..end]
}

#[derive(Default)]
struct Command {
    words: Vec<String>,
    reads: BTreeSet<String>,
    substitutions: Vec<Vec<Command>>,
    function: Option<Vec<Command>>,
}

// Keep command words and expansion names. Opaque arguments (including
// multiline Perl, jq and awk programs) cannot introduce shell calls.
fn commands(input: &mut Chars<'_>, end: Option<char>) -> Vec<Command> {
    let mut code = Vec::new();
    let mut cmd = Command::default();
    let mut word = String::new();
    let mut quoted = false;
    let mut parameter = 0;
    loop {
        let next = input.next();
        let ch = next.unwrap_or('\n');
        let syntax = !quoted && parameter == 0;
        match ch {
            '\\' => {
                if input.next().expect("installer: trailing escape") != '\n' {
                    word.push('@');
                }
            }
            '\'' if !quoted => {
                let start = input.as_str();
                let n = start.find('\'').expect("installer: unterminated literal");
                *input = start[n + 1..].chars();
                // A trap action is shell code evaluated when the signal arrives.
                if cmd.words == ["trap"] {
                    cmd.substitutions
                        .push(commands(&mut start[..n].chars(), None));
                }
                word.push('@');
            }
            '"' => {
                quoted = !quoted;
                word.push('@');
            }
            '$' => {
                let rest = input.as_str();
                if let Some(sub) = rest.strip_prefix('(') {
                    *input = sub.chars();
                    cmd.substitutions.push(commands(input, Some(')')));
                } else {
                    let name = if let Some(braced) = rest.strip_prefix('{') {
                        parameter += 1;
                        braced.strip_prefix('#').unwrap_or(braced)
                    } else {
                        rest
                    };
                    let key = identifier(name);
                    if !key.is_empty() {
                        cmd.reads.insert(key.to_owned());
                    }
                }
                word.push('@');
            }
            '}' if parameter > 0 => parameter -= 1,
            '#' if syntax && word.is_empty() => {
                *input = input.as_str().trim_start_matches(|c| c != '\n').chars();
            }
            '(' if syntax => {
                let rest = input
                    .as_str()
                    .strip_prefix(')')
                    .expect("installer: expected function");
                *input = rest
                    .trim_start()
                    .strip_prefix('{')
                    .expect("installer: expected body")
                    .chars();
                cmd.function = Some(commands(input, Some('}')));
            }
            '\u{60}' => panic!("installer: backtick substitution is unsupported"),
            _ if !syntax && next.is_some() => word.push(ch),
            _ if ch.is_whitespace() || ";|&)".contains(ch) || (ch == '}' && word.is_empty()) => {
                if !word.is_empty() {
                    cmd.words.push(std::mem::take(&mut word));
                }
                if ch != '\n' && ch.is_whitespace() {
                    continue;
                }
                if !cmd.words.is_empty() {
                    code.push(std::mem::take(&mut cmd));
                }
                if next.is_none() || next == end {
                    assert!(
                        syntax && next == end,
                        "installer: unmatched shell delimiter"
                    );
                    return code;
                }
            }
            _ => word.push(ch),
        }
    }
}

#[derive(Clone, Default)]
struct Scope<'a> {
    locals: BTreeSet<&'a str>,
    functions: BTreeMap<&'a str, &'a [Command]>,
    active: BTreeSet<&'a str>,
}

impl<'a> Scope<'a> {
    fn inspect(&mut self, commands: &'a [Command], evidence: &mut Evidence) {
        for cmd in commands {
            if let Some(body) = &cmd.function {
                let [name] = &cmd.words[..] else {
                    panic!("installer: unsupported function definition")
                };
                self.functions.insert(name, body);
                continue;
            }
            for name in &cmd.reads {
                if !self.locals.contains(name.as_str()) {
                    evidence.reads.insert(name.clone());
                }
            }
            for sub in &cmd.substitutions {
                self.clone().inspect(sub, evidence);
            }

            let mut words = cmd
                .words
                .iter()
                .map(String::as_str)
                .skip_while(|w| {
                    matches!(
                        *w,
                        "if" | "then" | "elif" | "else" | "while" | "do" | "!" | "{"
                    )
                })
                .peekable();
            if words.next_if_eq(&"for").is_some() {
                self.locals
                    .insert(words.next().expect("installer: missing loop variable"));
                continue;
            }
            words.next_if_eq(&"export");
            let mut bindings = Vec::new();
            while let Some(word) = words.peek()
                && let Some((name, _)) = word.split_once('=')
                && !name.is_empty()
                && identifier(name) == name
            {
                bindings.push(name);
                words.next();
            }
            // Only a standalone assignment persists. In particular, clearing
            // GH_TOKEN for curl must not conceal a subsequent inherited read.
            let Some(name) = words.next() else {
                self.locals.extend(bindings);
                continue;
            };
            assert!(
                !matches!(name, "eval" | "." | "source"),
                "installer: dynamic shell code"
            );
            if let Some(&body) = self.functions.get(name) {
                assert!(
                    self.active.insert(name),
                    "installer: recursive function {name}"
                );
                let temporary: Vec<_> = bindings
                    .into_iter()
                    .filter(|n| self.locals.insert(n))
                    .collect();
                self.inspect(body, evidence);
                for key in temporary {
                    self.locals.remove(key);
                }
                self.active.remove(name);
            }
        }
    }
}
