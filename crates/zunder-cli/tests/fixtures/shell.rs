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

#[derive(Default, PartialEq)]
enum End {
    #[default]
    Sequence,
    Conditional,
    Pipe,
    Pattern,
    Arm,
}

#[derive(Default)]
struct Command {
    end: End,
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
            '&' if word.ends_with(['<', '>']) => word.push(ch),
            _ if !syntax && next.is_some() => word.push(ch),
            _ if ch.is_whitespace() || ";|&)".contains(ch) || (ch == '}' && word.is_empty()) => {
                if !word.is_empty() {
                    cmd.words.push(std::mem::take(&mut word));
                }
                if ch != '\n' && ch.is_whitespace() {
                    continue;
                }
                cmd.end = match ch {
                    ';' | '&' | '|' if input.as_str().starts_with(ch) => {
                        input.next();
                        if ch == ';' {
                            End::Arm
                        } else {
                            End::Conditional
                        }
                    }
                    ')' if next != end => End::Pattern,
                    '|' => End::Pipe,
                    '&' => panic!("installer: background command"),
                    _ => End::Sequence,
                };
                if !cmd.words.is_empty() || cmd.end == End::Arm {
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

// A name is local after a conditional only if every path that reaches
// the following command assigned it. Include the implicit no-op path
// when there is no else, catch-all pattern or guaranteed loop iteration.
struct Paths<'a> {
    close: &'static str,
    entry: BTreeSet<&'a str>,
    common: Option<BTreeSet<&'a str>>,
    exhaustive: bool,
    terminated: bool,
}

impl<'a> Paths<'a> {
    fn join(&mut self, locals: &mut BTreeSet<&'a str>) {
        if !self.terminated {
            match &mut self.common {
                None => self.common = Some(locals.clone()),
                Some(common) => common.retain(|name| locals.contains(name)),
            }
        }
        self.terminated = false;
        locals.clone_from(&self.entry);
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
        let mut paths: Vec<Paths<'a>> = Vec::new();
        let mut conditional = false;
        let mut arm_ended = false;
        for cmd in commands {
            let temporary = conditional || cmd.end == End::Pipe;
            conditional = matches!(cmd.end, End::Conditional | End::Pipe);
            if let Some(body) = &cmd.function {
                let [name] = &cmd.words[..] else {
                    panic!("installer: unsupported function definition")
                };
                assert!(
                    !temporary && paths.is_empty(),
                    "installer: conditional function"
                );
                self.functions.insert(name, body);
                continue;
            }

            let first = cmd.words.first().map_or("", String::as_str);
            match first {
                "if" | "case" | "while" | "until" | "for" => {
                    assert!(
                        !temporary || (first == "case" && cmd.end == End::Pipe),
                        "installer: conditional compound command"
                    );
                    paths.push(Paths {
                        close: match first {
                            "if" => "fi",
                            "case" => "esac",
                            _ => "done",
                        },
                        entry: self.locals.clone(),
                        common: None,
                        // The emitted for loops have a fixed first item.
                        exhaustive: first == "for"
                            && cmd.words.get(2).is_some_and(|s| s == "in")
                            && cmd.words.get(3).is_some_and(|s| !identifier(s).is_empty()),
                        terminated: false,
                    });
                }
                "else" | "elif" => {
                    let path = paths.last_mut().expect("installer: expected if");
                    assert_eq!(path.close, "fi");
                    path.join(&mut self.locals);
                    path.exhaustive = first == "else";
                }
                "fi" | "done" | "esac" => {
                    let mut path = paths.pop().expect("installer: unmatched block");
                    assert_eq!(path.close, first);
                    if first != "esac" || !arm_ended {
                        path.join(&mut self.locals);
                    }
                    self.locals = if path.exhaustive {
                        path.common.unwrap_or(path.entry)
                    } else {
                        path.entry
                    };
                }
                _ => {}
            }
            for name in &cmd.reads {
                if !self.locals.contains(name.as_str()) {
                    evidence.reads.insert(name.clone());
                }
            }
            for sub in &cmd.substitutions {
                self.clone().inspect(sub, evidence);
            }

            if cmd.end == End::Pattern {
                let path = paths.last_mut().expect("installer: expected case");
                assert_eq!(path.close, "esac");
                path.exhaustive |= cmd.words.last().is_some_and(|word| word == "*");
            } else if first == "for" {
                self.locals
                    .insert(cmd.words.get(1).expect("installer: missing loop variable"));
            } else if temporary {
                // A short-circuited command can be skipped. Pipeline
                // elements cannot establish bindings in the parent shell.
                self.clone().simple(cmd, evidence);
            } else if self.simple(cmd, evidence)
                && let Some(path) = paths.last_mut()
            {
                path.terminated = true;
            }
            arm_ended = cmd.end == End::Arm;
            if arm_ended {
                let path = paths.last_mut().expect("installer: expected case arm");
                assert_eq!(path.close, "esac");
                path.join(&mut self.locals);
            }
        }
        assert!(paths.is_empty(), "installer: unterminated block");
    }

    // True when this command unconditionally ends the current branch.
    fn simple(&mut self, cmd: &'a Command, evidence: &mut Evidence) -> bool {
        let mut words = cmd
            .words
            .iter()
            .map(String::as_str)
            .skip_while(|w| {
                matches!(
                    *w,
                    "if" | "then" | "elif" | "else" | "while" | "until" | "do" | "!" | "{"
                )
            })
            .peekable();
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
            return false;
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
        matches!(name, "die" | "exit" | "return")
    }
}
