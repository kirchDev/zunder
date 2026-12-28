use std::ffi::OsString;

use clap::{Arg, ArgAction, Command};
use clap_lex::{ArgCursor, OsStrExt, RawArgs, ShortFlags};

struct Level<'a> {
    command: &'a Command,
    name: OsString,
    args: Vec<OsString>,
    globals: Vec<OsString>,
}

impl<'a> Level<'a> {
    fn new(command: &'a Command, name: OsString) -> Self {
        Self {
            command,
            name,
            args: Vec::new(),
            globals: Vec::new(),
        }
    }
}

// clap validates each command before propagating globals. Supply the other
// levels' occurrences at each command boundary. Keep originals in place so
// removing a flag cannot turn its neighbor into an option value.
pub(crate) fn options(root: &Command, args: Vec<OsString>) -> Vec<OsString> {
    let mut raw = RawArgs::new(args);
    let mut cursor = raw.cursor();
    let Some(bin) = raw.next_os(&mut cursor) else {
        return Vec::new();
    };
    let mut parents = Vec::new();
    let mut level = Level::new(root, bin.to_owned());
    let mut positional = 1;

    while !raw.is_end(&cursor) {
        let token = raw.next(&mut cursor).unwrap();
        let value = token.to_value_os();
        let command = level.command;
        if token.is_escape()
            || (value == "help"
                && command.has_subcommands()
                && !command.is_disable_help_subcommand_set())
        {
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
                level = Level::new(child, prefix);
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
            let child = if let Some((Ok(name), None)) = token.to_long() {
                command.get_subcommands().find(|child| {
                    child.get_long_flag() == Some(name)
                        || child.get_all_long_flag_aliases().any(|alias| alias == name)
                })
            } else {
                command.find_subcommand(value)
            };
            if let Some(child) = child {
                parents.push(level);
                level = Level::new(child, value.to_owned());
                positional = 1;
                continue;
            }
            level.args.push(value.to_owned());
            let Some((Ok(name), attached)) = token.to_long() else {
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
            let Some(arg) = command.get_arguments().find(|arg| {
                arg.get_long() == Some(name)
                    || arg
                        .get_all_aliases()
                        .is_some_and(|aliases| aliases.contains(&name))
            }) else {
                break;
            };
            (arg, attached.is_some())
        };
        let start = level.args.len() - 1;
        if !attached && !arg.is_require_equals_set() {
            copy_values(&mut level, arg, &raw, &mut cursor);
        }
        if is_framework(root, arg) {
            level.globals.extend_from_slice(&level.args[start..]);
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
            && level.command.find_subcommand(value).is_some()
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
