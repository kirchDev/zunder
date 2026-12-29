use std::{
    cell::OnceCell,
    ffi::{OsStr, OsString},
};

use clap::{Arg, ArgAction, ColorChoice, Command, ValueEnum};
use clap_lex::{OsStrExt, ParsedArg, RawArgs, ShortFlags};

struct Level<'a> {
    command: &'a Command,
    settings: &'a Command,
    infer_commands: OnceCell<bool>,
    infer_options: OnceCell<bool>,
    position: usize,
    pending_positional: Option<&'a Arg>,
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
            position: 1,
            pending_positional: None,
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

    fn positional(&self) -> Option<&'a Arg> {
        self.command
            .get_positionals()
            .find(|arg| arg.get_index() == Some(self.position))
    }

    fn named_command(&self, value: &OsStr) -> Option<&'a Command> {
        if self.command.is_args_conflicts_with_subcommands_set() && !self.args.is_empty() {
            return None;
        }
        self.subcommand(value)
    }

    // Follow clap_builder's Parser::parse, parse_long_arg and parse_short_arg.
    // A pending value suppresses ordinary command names. Hyphenated words
    // have separate rules for an active argument and an unstarted positional.
    fn word<'v>(&self, token: &ParsedArg<'v>, pending: Option<&Arg>) -> Word<'a, 'v> {
        if (pending.is_none() || self.command.is_subcommand_precedence_over_arg_set())
            && let Some(child) = self.named_command(token.to_value_os())
        {
            return Word::Command(child);
        }
        if pending.is_some_and(|arg| accepts_as_value(arg, token)) {
            return Word::Value;
        }
        if token.is_escape() {
            return Word::Stop;
        }
        if let Some((name, attached)) = token.to_long() {
            if let Ok(name) = name {
                if let Some(arg) = self.long_arg(name) {
                    return Word::Long(arg, attached);
                }
                if let Some(child) = self.long_command(name) {
                    return Word::Command(child);
                }
            }
            if !self.positional().is_some_and(allows_hyphens) {
                return Word::Unknown;
            }
        }
        if let Some(shorts) = token.to_short() {
            // clap treats the entire cluster as data if any short is unknown.
            if let Some(arg) = self.positional()
                && ((arg.is_allow_negative_numbers_set() && shorts.is_negative_number())
                    || (allows_hyphens(arg)
                        && shorts
                            .clone()
                            .any(|c| c.ok().and_then(|c| short_arg(self.command, c)).is_none())))
            {
                return Word::Value;
            }
            return Word::Short(shorts);
        }
        Word::Value
    }

    // A missing or variadic penultimate positional may need to leave
    // the last value before a flag or command for the final positional.
    fn final_positional(&self, arg: &Arg, next: Option<ParsedArg<'_>>) -> Option<&'a Arg> {
        let count = self.command.get_positionals().count();
        if self.position + 1 != count || arg.get_value_terminator().is_some() {
            return None;
        }
        let last = self
            .command
            .get_positionals()
            .find(|a| a.get_index() == Some(count))?;
        let variadic = !last.is_last_set()
            && self
                .command
                .get_positionals()
                .any(|a| a.get_index() != Some(count) && multiple(a));
        if !variadic && !self.command.is_allow_missing_positional_set() {
            return None;
        }
        let at_end = next.is_none_or(|word| {
            ((word.is_long() || word.is_short()) && !accepts_as_value(arg, &word))
                || self.named_command(word.to_value_os()).is_some()
        });
        at_end.then_some(last)
    }

    fn take_positional(&mut self, value: &OsStr, next: Option<ParsedArg<'_>>) -> Positional {
        let Some(mut arg) = self.positional() else {
            return if self.command.is_allow_external_subcommands_set() {
                Positional::Tail
            } else {
                Positional::Unexpected
            };
        };
        if let Some(last) = self.final_positional(arg, next) {
            self.position += 1;
            arg = last;
        }
        // A last positional can only start after --, where scanning already stops.
        if arg.is_last_set() {
            return Positional::Unexpected;
        }
        if arg.is_trailing_var_arg_set() {
            return Positional::Tail;
        }
        if multiple(arg) && !terminates(arg, value) {
            self.pending_positional = Some(arg);
        } else {
            self.position += 1;
        }
        Positional::Consumed
    }
}

enum Positional {
    Consumed,
    Tail,
    Unexpected,
}

enum Word<'a, 'v> {
    Command(&'a Command),
    Long(&'a Arg, Option<&'v OsStr>),
    Short(ShortFlags<'v>),
    Value,
    Unknown,
    Stop,
}

fn multiple(arg: &Arg) -> bool {
    arg.get_num_args().unwrap() != clap::builder::ValueRange::SINGLE
        || matches!(arg.get_action(), ArgAction::Append)
}

fn terminates(arg: &Arg, value: &OsStr) -> bool {
    arg.get_value_terminator()
        .is_some_and(|term| value == term.as_str())
}

fn allows_hyphens(arg: &Arg) -> bool {
    arg.is_allow_hyphen_values_set() && !arg.is_last_set()
}

fn accepts_as_value(arg: &Arg, token: &ParsedArg<'_>) -> bool {
    arg.is_allow_hyphen_values_set()
        || (arg.is_allow_negative_numbers_set() && token.is_negative_number())
}

fn short_arg(command: &Command, short: char) -> Option<&Arg> {
    command.get_arguments().find(|arg| {
        arg.get_short() == Some(short)
            || arg
                .get_all_short_aliases()
                .is_some_and(|aliases| aliases.contains(&short))
    })
}

// clap validates each command before propagating globals. Supply the other
// levels' occurrences at each command boundary. Keep originals in place so
// removing a flag cannot turn its neighbor into an option value.
pub(crate) fn options(
    root: &Command,
    settings: &Command,
    args: Vec<OsString>,
) -> (Vec<OsString>, ColorChoice) {
    let raw = RawArgs::new(args);
    let mut cursor = raw.cursor();
    let Some(bin) = raw.next_os(&mut cursor) else {
        return (Vec::new(), ColorChoice::Auto);
    };
    let mut parents = Vec::new();
    let mut diagnostic_only = None;
    let mut level = Level::new(root, settings, bin.to_owned());
    'args: while !raw.is_end(&cursor) {
        let token = raw.next(&mut cursor).unwrap();
        let value = token.to_value_os();
        let command = level.command;
        let settings = level.settings;
        let pending = level.pending_positional.take();
        let (arg, attached) = match level.word(&token, pending) {
            Word::Unknown => {
                // Later flags still control rendering. Copying them into an ancestor
                // could make clap report a different error first.
                diagnostic_only.get_or_insert_with(Vec::new);
                level.args.push(value.to_owned());
                continue;
            }
            Word::Stop => {
                level.args.push(value.to_owned());
                break;
            }
            Word::Value => {
                level.args.push(value.to_owned());
                match level.take_positional(value, raw.peek(&cursor)) {
                    Positional::Consumed => {}
                    Positional::Tail => break,
                    Positional::Unexpected => {
                        diagnostic_only.get_or_insert_with(Vec::new);
                    }
                }
                continue;
            }
            Word::Command(child) => {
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
                continue;
            }
            Word::Long(arg, attached) => {
                level.args.push(value.to_owned());
                if is_framework(root, arg) {
                    // Inference can differ between levels. Copy only canonical names.
                    let mut canonical = OsString::from(format!("--{}", arg.get_long().unwrap()));
                    if let Some(value) = attached {
                        canonical.push("=");
                        canonical.push(value);
                    }
                    diagnostic_only
                        .as_mut()
                        .unwrap_or(&mut level.globals)
                        .push(canonical);
                }
                (arg, attached.is_some())
            }
            Word::Short(mut shorts) => {
                let mut part = value.to_owned();
                loop {
                    let globals = diagnostic_only.as_mut().unwrap_or(&mut level.globals);
                    let (prefix, boundary) = cluster(root, level.command, &mut shorts, globals);
                    let Boundary::Command(child) = boundary else {
                        level.args.push(part);
                        if let Boundary::Value(arg) = boundary {
                            break (arg, !shorts.is_empty());
                        }
                        if matches!(boundary, Boundary::Unknown) {
                            diagnostic_only.get_or_insert_with(Vec::new);
                        }
                        continue 'args;
                    };
                    let next = Level::new(
                        child,
                        level.settings.find_subcommand(child.get_name()).unwrap(),
                        prefix,
                    );
                    // clap checks the whole word for positional ownership before
                    // skipping short flags already handled by ancestor commands.
                    let rest = shorts.clone().next_value_os();
                    let positional =
                        rest.is_some() && matches!(next.word(&token, None), Word::Value);
                    if !positional && rest.is_some_and(|tail| tail.starts_with("-")) {
                        // Never turn a malformed suffix into a long option.
                        level.args.push(part);
                        break 'args;
                    }
                    parents.push(level);
                    level = next;
                    let Some(rest) = rest else { continue 'args };
                    if positional {
                        raw.seek(&mut cursor, clap_lex::SeekFrom::Current(-1));
                        continue 'args;
                    }
                    part = OsString::from("-");
                    part.push(rest);
                }
            }
        };
        if !attached && !arg.is_require_equals_set() {
            for _ in 0..arg.get_num_args().unwrap().max_values() {
                let Some(next) = raw.peek(&cursor) else { break };
                if !matches!(level.word(&next, Some(arg)), Word::Value) {
                    break;
                }
                let value = raw.next_os(&mut cursor).unwrap();
                level.args.push(value.to_owned());
                if terminates(arg, value) {
                    break;
                }
                if is_framework(root, arg) {
                    // Keep the copied value attached even if a different level
                    // gives precedence to a command with this name.
                    let globals = diagnostic_only.as_mut().unwrap_or(&mut level.globals);
                    let option = globals.last_mut().unwrap();
                    option.push("=");
                    option.push(value);
                }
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
    // Help and parse failures have no matches. Use only framework options
    // recognized above, never positional values or an external command’s tail.
    let mut color = ColorChoice::Auto;
    for option in parents
        .iter()
        .flat_map(|level| &level.globals)
        .chain(diagnostic_only.iter().flatten())
        .filter_map(|arg| arg.to_str())
    {
        if let Some(value) = option.strip_prefix("--color=") {
            color = ColorChoice::from_str(value, false).unwrap_or(ColorChoice::Never);
        }
        if option == "--json"
            || option
                .strip_prefix("--format=")
                .is_some_and(|v| v != "human")
        {
            return (result, ColorChoice::Never);
        }
    }
    (result, color)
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
    Unknown,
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
        let Ok(short) = short else {
            return (prefix.into(), Boundary::Unknown);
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
        let Some(arg) = short_arg(command, short) else {
            return (prefix.into(), Boundary::Unknown);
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
