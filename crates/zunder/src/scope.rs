use std::{
    cell::OnceCell,
    ffi::{OsStr, OsString},
};

use clap::{Arg, ArgAction, Command};
use clap_lex::{ArgCursor, OsStrExt, RawArgs, ShortFlags};

struct Level<'a> {
    command: &'a Command,
    settings: &'a Command,
    infer_commands: OnceCell<bool>,
    infer_options: OnceCell<bool>,
    name: OsString,
    args: Vec<OsString>,
    globals: Vec<OsString>,
}

impl<'a> Level<'a> {
    fn new(command: &'a Command, settings: &'a Command, name: OsString) -> Self {
        Self {
            command,
            settings,
            infer_commands: OnceCell::new(),
            infer_options: OnceCell::new(),
            name,
            args: Vec::new(),
            globals: Vec::new(),
        }
    }

    fn subcommand(&self, name: &OsStr) -> Option<&'a Command> {
        lookup(
            self.command.get_subcommands(),
            |child| std::iter::once(child.get_name()).chain(child.get_all_aliases()),
            name.to_str()?,
            || self.infer_commands(),
        )
    }

    fn long_arg(&self, name: &str) -> Option<&'a Arg> {
        lookup(
            self.command.get_arguments(),
            |arg| {
                arg.get_long()
                    .into_iter()
                    .chain(arg.get_all_aliases().into_iter().flatten())
            },
            name,
            || *self.infer_options.get_or_init(|| self.infers("--opt")),
        )
    }

    fn long_command(&self, name: &str) -> Option<&'a Command> {
        lookup(
            self.command.get_subcommands(),
            |child| {
                child
                    .get_long_flag()
                    .into_iter()
                    .chain(child.get_all_long_flag_aliases())
            },
            name,
            || self.infer_commands(),
        )
    }

    fn infer_commands(&self) -> bool {
        *self.infer_commands.get_or_init(|| self.infers("com"))
    }

    fn infers(&self, prefix: &str) -> bool {
        let probe = self
            .settings
            .find_subcommand(PROBE)
            .unwrap()
            .find_subcommand("probe")
            .unwrap();
        probe
            .clone()
            .ignore_errors(false)
            .no_binary_name(false)
            .try_get_matches_from(["probe", prefix])
            .is_ok()
    }
}

// clap validates each command before propagating globals. Supply the other
// levels' occurrences at each command boundary. Keep originals in place so
// removing a flag cannot turn its neighbor into an option value.
pub(crate) fn options(root: &Command, settings: &Command, args: Vec<OsString>) -> Vec<OsString> {
    let mut raw = RawArgs::new(args);
    let mut cursor = raw.cursor();
    let Some(bin) = raw.next_os(&mut cursor) else {
        return Vec::new();
    };
    let mut parents = Vec::new();
    let mut level = Level::new(root, settings, bin.to_owned());
    let mut positional = 1;

    while !raw.is_end(&cursor) {
        let token = raw.next(&mut cursor).unwrap();
        let value = token.to_value_os();
        let command = level.command;
        let settings = level.settings;
        if token.is_escape() {
            level.args.push(value.to_owned());
            break;
        }
        let (arg, attached) = if let Some(mut shorts) = token.to_short() {
            let (prefix, boundary) = cluster(root, command, &mut shorts, &mut level.globals);
            if let Boundary::Command(child) = boundary {
                let rest = shorts.next_value_os();
                if rest.is_some_and(|tail| tail.starts_with("-")) {
                    // Let clap diagnose a malformed cluster without manufacturing a long flag.
                    level.args.push(value.to_owned());
                    break;
                }
                parents.push(level);
                level = Level::new(
                    child,
                    settings.find_subcommand(child.get_name()).unwrap(),
                    prefix,
                );
                positional = 1;
                if let Some(rest) = rest {
                    let mut tail = OsString::from("-");
                    tail.push(rest);
                    raw.insert(&cursor, [tail]);
                }
                continue;
            }
            let mut word = prefix;
            let rest = shorts.next_value_os();
            if let Some(rest) = rest {
                word.push(rest);
            }
            level.args.push(word);
            let Boundary::Value(arg) = boundary else {
                continue;
            };
            (arg, rest.is_some())
        } else {
            let long = token.to_long();
            let option = long.and_then(|(name, _)| level.long_arg(name.ok()?));
            let child = match long {
                Some((Ok(name), _)) if option.is_none() => level.long_command(name),
                None => level.subcommand(value),
                _ => None,
            };
            if let Some(child) = child {
                if child.get_name() == "help" && !command.is_disable_help_subcommand_set() {
                    level.args.push(value.to_owned());
                    break;
                }
                parents.push(level);
                level = Level::new(
                    child,
                    settings.find_subcommand(child.get_name()).unwrap(),
                    value.to_owned(),
                );
                positional = 1;
                continue;
            }
            level.args.push(value.to_owned());
            let Some((Ok(_), attached)) = long else {
                let Some(arg) = command
                    .get_positionals()
                    .find(|arg| arg.get_index() == Some(positional))
                else {
                    // External commands own their entire tail.
                    break;
                };
                if arg.is_trailing_var_arg_set() {
                    break;
                }
                if arg.get_num_args().unwrap().max_values() == 1
                    || arg
                        .get_value_terminator()
                        .is_some_and(|term| value == term.as_str())
                {
                    positional += 1;
                }
                continue;
            };
            let Some(arg) = option else {
                break;
            };
            (arg, attached.is_some())
        };
        let start = level.args.len() - 1;
        if !attached && !arg.is_require_equals_set() {
            copy_values(&mut level, arg, &raw, &mut cursor);
        }
        if is_framework(root, arg) {
            // The same abbreviation can be ambiguous or disabled on another level.
            if let Some((Ok(_), attached)) = token.to_long() {
                let mut canonical = OsString::from(format!("--{}", arg.get_long().unwrap()));
                if let Some(value) = attached {
                    canonical.push("=");
                    canonical.push(value);
                }
                level.globals.push(canonical);
                level.globals.extend_from_slice(&level.args[start + 1..]);
            } else {
                level.globals.extend_from_slice(&level.args[start..]);
            }
        }
    }

    let mut result = Vec::new();
    let leaf = parents.len();
    parents.push(level);
    for (depth, level) in parents.iter().enumerate() {
        result.push(level.name.clone());
        if depth != 0 && (depth == leaf || !level.command.is_args_conflicts_with_subcommands_set())
        {
            for (source, other) in parents.iter().enumerate() {
                if source != depth {
                    result.extend_from_slice(&other.globals);
                }
            }
        }
        result.extend_from_slice(&level.args);
    }
    result.extend(raw.remaining(&mut cursor).map(OsString::from));
    result
}

const PROBE: &str = "\0";

// clap inherits both inference settings but keeps their getters private.
// Give the validation tree a child that inherits settings only. Its fixed
// tokens never reach a tool parser or appear in the invocation's metadata.
pub(crate) fn with_probes(command: Command) -> Command {
    let probe = Command::new(PROBE)
        .defer(|cmd| cmd.mut_args(|arg| Arg::new(arg.get_id().clone())))
        .subcommand(
            Command::new("probe")
                .arg(Arg::new("option").long("option").action(ArgAction::SetTrue))
                .subcommand(Command::new("command")),
        );
    // A leaf may have a required last positional, incompatible with children.
    command
        .mut_subcommands(with_probes)
        .subcommand_negates_reqs(true)
        .subcommand(probe)
}

// Exact names win even if they prefix another name. Several matching
// aliases of one candidate still count as just one candidate.
fn lookup<'a, T: 'a, I: Iterator<Item = &'a str>>(
    candidates: impl Iterator<Item = &'a T>,
    names: impl Fn(&'a T) -> I,
    name: &str,
    infer: impl FnOnce() -> bool,
) -> Option<&'a T> {
    let mut found = None;
    let mut ambiguous = false;
    for candidate in candidates {
        let mut matched = false;
        for spelling in names(candidate) {
            if spelling == name {
                return Some(candidate);
            }
            matched |= spelling.starts_with(name);
        }
        if matched {
            ambiguous |= found.replace(candidate).is_some();
        }
    }
    found.filter(|_| !ambiguous && infer())
}

fn is_framework(root: &Command, arg: &Arg) -> bool {
    root.get_arguments().any(|global| {
        global.get_id() == arg.get_id()
            && !matches!(global.get_action(), ArgAction::Help | ArgAction::Version)
    })
}

enum Boundary<'a> {
    Command(&'a Command),
    Value(&'a Arg),
    End,
}

// Split only at a command boundary. A value-taking option owns the remainder,
// including any bytes that do not form UTF-8.
fn cluster<'a>(
    root: &Command,
    command: &'a Command,
    shorts: &mut ShortFlags<'_>,
    globals: &mut Vec<OsString>,
) -> (OsString, Boundary<'a>) {
    let mut prefix = String::from("-");
    while let Some(short) = shorts.next_flag() {
        let short = match short {
            Ok(short) => short,
            Err(bytes) => {
                let mut word = OsString::from(prefix);
                word.push(bytes);
                return (word, Boundary::End);
            }
        };
        prefix.push(short);
        if let Some(child) = command.get_subcommands().find(|child| {
            child.get_short_flag() == Some(short)
                || child
                    .get_all_short_flag_aliases()
                    .any(|alias| alias == short)
        }) {
            return (prefix.into(), Boundary::Command(child));
        }
        let Some(arg) = command.get_arguments().find(|arg| {
            arg.get_short() == Some(short)
                || arg
                    .get_all_short_aliases()
                    .is_some_and(|aliases| aliases.contains(&short))
        }) else {
            break;
        };
        if arg.is_require_equals_set()
            && arg.get_num_args().unwrap().min_values() == 0
            && !matches!(shorts.clone().next_flag(), Some(Ok('=')))
        {
            continue;
        }
        if arg.get_action().takes_values() {
            return (prefix.into(), Boundary::Value(arg));
        }
        if is_framework(root, arg) {
            globals.push(format!("-{short}").into());
        }
    }
    (prefix.into(), Boundary::End)
}

fn copy_values(level: &mut Level, arg: &Arg, raw: &RawArgs, cursor: &mut ArgCursor) {
    for _ in 0..arg.get_num_args().unwrap().max_values() {
        let Some(next) = raw.peek(cursor) else { break };
        let value = next.to_value_os();
        if level.command.is_subcommand_precedence_over_arg_set()
            && level.subcommand(value).is_some()
        {
            break;
        }
        let end = arg
            .get_value_terminator()
            .is_some_and(|term| value == term.as_str());
        if !end
            && (next.is_long() || next.is_short() || next.is_escape())
            && !arg.is_allow_hyphen_values_set()
            && !(arg.is_allow_negative_numbers_set() && next.is_negative_number())
        {
            break;
        }
        level.args.push(raw.next_os(cursor).unwrap().to_owned());
        if end {
            break;
        }
    }
}
