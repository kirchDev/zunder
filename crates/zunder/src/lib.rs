//! Compose a tool's clap commands and run a single invocation.

use std::{collections::HashSet, ffi::OsString, io::Write, process::ExitCode};

use clap::{Arg, ArgGroup, ArgMatches, Command, Id, Subcommand};
use zunder_term::CheckedWriter;
pub use zunder_term::{BrandColor, Palette, Role, Stream};

/// Completed results go to stdout. Errors and handled aborts go to stderr.
/// Payloads are written verbatim, including any final newline.
pub enum Outcome {
    Success(String),
    Finding(String),
    Error(String),
    Abort(String),
}

impl Outcome {
    fn render(self, mut stdout: impl Write, mut stderr: impl Write) -> ExitCode {
        let (code, text, stream, sink): (_, _, _, &mut dyn Write) = match self {
            Self::Success(text) => (0, text, Stream::Stdout, &mut stdout),
            Self::Finding(text) => (1, text, Stream::Stdout, &mut stdout),
            Self::Error(text) => (2, text, Stream::Stderr, &mut stderr),
            Self::Abort(text) => (130, text, Stream::Stderr, &mut stderr),
        };
        let mut writer = CheckedWriter::new(stream, sink);
        let result = writer
            .write_all(text.as_bytes())
            .and_then(|_| writer.flush());
        ExitCode::from(if result.is_ok() { code } else { 2 })
    }
}

#[cfg(feature = "completion")]
mod completion;
mod globals;
mod info;
mod scope;
#[cfg(feature = "completion")]
pub mod shell;
pub use globals::Globals;
pub use info::Info;
pub use zunder_config as config;
pub use zunder_output as output;
#[cfg(feature = "process")]
pub use zunder_process as process;
#[cfg(feature = "update")]
pub use zunder_update as update;
pub use zunder_version::BuildIdentity;

#[derive(Clone, Copy)]
pub enum Builtin {
    Completion,
    Info,
    SelfUpdate,
}

type Handler<'a, C> = Box<dyn FnOnce(C, &Globals) -> Outcome + 'a>;
type CustomHandler<'a> = Box<dyn FnOnce(&Command, &Globals) -> Outcome + 'a>;
type BareHandler<'a> = Box<dyn FnOnce(&Globals) -> Outcome + 'a>;

enum BuiltinHandler<'a> {
    Custom(CustomHandler<'a>),
    OfflineInfo(Info<'a>),
}

/// A single invocation of a tool with clap subcommands.
pub struct App<'a, C> {
    command: Command,
    #[cfg(feature = "completion")]
    completion: bool,
    terminal: globals::Terminal,
    short_version: bool,
    bare: Option<BareHandler<'a>>,
    bare_flags: bool,
    parse_error: Option<Box<dyn FnOnce(clap::Error) -> Outcome + 'a>>,
    decode: fn(ArgMatches) -> Result<C, clap::Error>,
    legacy: Vec<(&'static str, output::Schema)>,
    formats: Vec<(&'static str, &'static str)>,
    builtins: Vec<(&'static str, BuiltinHandler<'a>)>,
    handler: Handler<'a, C>,
}

impl<'a, C: Subcommand> App<'a, C> {
    pub fn new(
        name: impl Into<clap::builder::Str>,
        version: &'static str,
        handler: impl FnOnce(C, &Globals) -> Outcome + 'a,
    ) -> Self {
        Self::build(
            C::augment_subcommands(Command::new(name)).version(version),
            |mut matches| C::from_arg_matches_mut(&mut matches),
            handler,
        )
    }
}

impl<'a> App<'a, ArgMatches> {
    /// Adapt an existing clap builder tree. Leave the global flags to the framework.
    pub fn from_command(
        command: Command,
        handler: impl FnOnce(ArgMatches, &Globals) -> Outcome + 'a,
    ) -> Self {
        Self::build(command, Ok, handler)
    }
}

impl<'a, C> App<'a, C> {
    fn build(
        command: Command,
        decode: fn(ArgMatches) -> Result<C, clap::Error>,
        handler: impl FnOnce(C, &Globals) -> Outcome + 'a,
    ) -> Self {
        Self {
            command,
            decode,
            handler: Box::new(handler),
            terminal: globals::Terminal::default(),
            builtins: Vec::new(),
            formats: Vec::new(),
            legacy: Vec::new(),
            #[cfg(feature = "completion")]
            completion: false,
            short_version: false,
            bare: None,
            bare_flags: false,
            parse_error: None,
        }
    }

    /// Set the root help summary.
    pub fn about(mut self, text: &'static str) -> Self {
        self.command = self.command.about(text);
        self
    }

    /// Render clap exits, including help and version, in an existing tool's format.
    pub fn on_parse_error(mut self, handler: impl FnOnce(clap::Error) -> Outcome + 'a) -> Self {
        self.parse_error = Some(Box::new(handler));
        self
    }

    /// Use the consumer’s generated palette for human output.
    pub fn palette(mut self, palette: Palette) -> Self {
        self.terminal.palette = Some(palette);
        self
    }

    /// Allow an extra format on a canonical command path, such as `repo list`.
    pub fn format(mut self, command: &'static str, format: &'static str) -> Self {
        if command != "info"
            || !self
                .builtins
                .iter()
                .any(|(_, handler)| matches!(handler, BuiltinHandler::OfflineInfo(_)))
        {
            self.formats.push((command, format));
        }
        self
    }

    /// Allow a previous JSON representation on this canonical command path.
    /// The handler chooses its renderer using Globals::schema.
    pub fn legacy_json(mut self, command: &'static str, default: output::Schema) -> Self {
        self.legacy.push((command, default));
        self
    }

    /// Reserve -v for a version-only response and keep --verbose for reporting.
    pub fn short_version(mut self) -> Self {
        self.short_version = true;
        self
    }

    /// Register a handler and expose its command in help. No built-ins are enabled by default.
    pub fn builtin(
        mut self,
        builtin: Builtin,
        handler: impl FnOnce(&Command, &Globals) -> Outcome + 'a,
    ) -> Self {
        let name = match builtin {
            Builtin::Completion => "completion",
            Builtin::Info => "info",
            Builtin::SelfUpdate => "self-update",
        };
        self.command = self.command.subcommand(Command::new(name));
        self.builtins
            .push((name, BuiltinHandler::Custom(Box::new(handler))));
        self
    }

    /// Register the offline report in place of a custom Builtin::Info handler.
    pub fn info(mut self, info: Info<'a>) -> Self {
        // The report renders only human and JSON, regardless of registration order.
        self.formats.retain(|(command, _)| *command != "info");
        self.command = self.command.subcommand(info.command());
        self.builtins
            .push(("info", BuiltinHandler::OfflineInfo(info)));
        self
    }

    /// Handle an invocation with just the program name.
    pub fn bare(mut self, handler: impl FnOnce() -> Outcome + 'a) -> Self {
        self.bare = Some(Box::new(|_| handler()));
        self.bare_flags = false;
        self
    }

    /// Handle an invocation without a subcommand, including global output options.
    pub fn bare_with_globals(mut self, handler: impl FnOnce(&Globals) -> Outcome + 'a) -> Self {
        self.bare = Some(Box::new(handler));
        self.bare_flags = true;
        self
    }

    fn requires_command(&self, len: usize) -> bool {
        self.bare.is_none() || (!self.bare_flags && len != 1)
    }

    /// Build the same validated clap tree as dispatch, without running any handler.
    pub fn command(&self) -> Result<Command, String> {
        self.compose(!self.bare_flags).map(|(command, _)| command)
    }

    /// Parse an invocation including argv[0], checking command-specific output
    /// settings without calling a built-in or domain handler.
    pub fn check_args(&self, args: &[String]) -> Result<(), String> {
        self.check_example_args(args, &[])
    }

    // Only the reference checker may treat displayed value names as symbolic.
    // Dispatch and literal checks always retain the original value parsers.
    #[doc(hidden)]
    pub fn check_example_args(
        &self,
        args: &[String],
        placeholders: &[(usize, Id, String)],
    ) -> Result<(), String> {
        let (mut command, tool) = self.compose(self.requires_command(args.len()))?;
        if !placeholders.is_empty() {
            command = symbolic(command, 0, placeholders);
        }
        let (args, _) = scope::options(&command, &tool, args.iter().map(OsString::from).collect());
        match command.try_get_matches_from(args) {
            Ok(matches) => Globals::validate(&matches, &self.formats, &self.legacy, placeholders)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            Err(e) if !e.use_stderr() => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn compose(&self, required: bool) -> Result<(Command, Command), String> {
        let mut tool = self.command.clone();
        if self.short_version {
            if tool.get_version().is_none() {
                return Err("short version requires a command version".into());
            }
            tool = tool.propagate_version(true);
        }
        let mut command = globals::install(
            zunder_output::with_output(tool.clone()),
            &globals::flags(self.short_version),
        )
        .subcommand_required(required);
        validate(&command, &Inherited::default(), &mut tool)?.check_groups(&mut tool)?;
        if let Some(palette) = self.terminal.palette {
            command = command.styles(self.terminal.styles(palette));
        }
        command.build();
        Ok((command, tool))
    }

    pub fn run(mut self) -> ExitCode {
        use std::io::IsTerminal;
        if self.terminal.palette.is_some() {
            self.terminal.stdout = std::io::stdout().is_terminal();
            self.terminal.stderr = std::io::stderr().is_terminal();
        }
        self.run_from(std::env::args_os(), std::io::stdout(), std::io::stderr())
    }

    /// Parse OS arguments including argv[0]. Treat supplied writers as redirected.
    pub fn run_from(
        mut self,
        args: impl IntoIterator<Item = impl Into<OsString>>,
        mut stdout: impl Write,
        mut stderr: impl Write,
    ) -> ExitCode {
        self.terminal.detect();
        let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
        let tool;
        (self.command, tool) = match self.compose(self.requires_command(args.len())) {
            Ok(commands) => commands,
            Err(message) => {
                return Outcome::Error(format!("error: {message}\n")).render(stdout, stderr);
            }
        };
        #[cfg(feature = "completion")]
        if self.completion
            && let Some(result) = completion::early(&mut self.command, &args)
        {
            return result.render(stdout, stderr);
        }
        let (args, color) = scope::options(&self.command, &tool, args);
        // clap’s ANSI view includes raw argument bytes alongside its own styles.
        // Fall back to its plain view if an argument could introduce an escape.
        let safe = self.terminal.palette.is_some()
            && !args
                .iter()
                .any(|arg| arg.to_string_lossy().contains(['\x1b', '\u{9b}']));
        let color_stdout = safe && self.terminal.enabled(color, Stream::Stdout);
        let color_stderr = safe && self.terminal.enabled(color, Stream::Stderr);
        let outcome = self
            .command
            .try_get_matches_from_mut(args)
            .and_then(|matches| {
                let globals =
                    Globals::resolve(&matches, &self.formats, &self.legacy, self.terminal)
                        .map_err(|error| error.with_cmd(&self.command))?;
                if matches.subcommand().is_none()
                    && let Some(handler) = self.bare
                {
                    return Ok(handler(&globals).render(&mut stdout, &mut stderr));
                }
                let selected = registered_subcommand(&matches).map(|(name, _)| name);
                #[cfg(feature = "completion")]
                if self.completion
                    && let Some(("completion", sub)) = registered_subcommand(&matches)
                {
                    return Ok(completion::script(
                        self.command.get_name(),
                        sub.get_one::<String>("shell").unwrap(),
                    )
                    .render(&mut stdout, &mut stderr));
                }
                for (name, handler) in self.builtins {
                    if selected == Some(name) {
                        return Ok(match handler {
                            BuiltinHandler::Custom(run) => {
                                run(&self.command, &globals).render(&mut stdout, &mut stderr)
                            }
                            BuiltinHandler::OfflineInfo(info) => {
                                info.run(&self.command, &matches, &mut stdout, &mut stderr)
                            }
                        });
                    }
                }
                let command = (self.decode)(matches)?;
                Ok((self.handler)(command, &globals).render(&mut stdout, &mut stderr))
            });
        outcome.unwrap_or_else(|error| {
            if let Some(handler) = self.parse_error {
                return handler(error).render(stdout, stderr);
            }
            let outcome = if error.kind() == clap::error::ErrorKind::DisplayVersion {
                Outcome::Success(if self.short_version {
                    format!("{}\n", self.command.get_version().unwrap())
                } else {
                    error.to_string()
                })
            } else {
                let (colored, outcome): (_, fn(String) -> Outcome) = if error.use_stderr() {
                    (color_stderr, Outcome::Error)
                } else {
                    (color_stdout, Outcome::Success)
                };
                outcome(if colored {
                    error.render().ansi().to_string()
                } else {
                    error.to_string()
                })
            };
            outcome.render(stdout, stderr)
        })
    }
}

// A symbolic value still participates in clap's arity, required-argument and
// conflict checks. Never relax a sibling's parser or accept a different literal.
fn symbolic(command: Command, depth: usize, placeholders: &[(usize, Id, String)]) -> Command {
    command
        .mut_args(|arg| {
            let tokens: Vec<_> = placeholders
                .iter()
                .filter(|(level, id, _)| {
                    id == arg.get_id()
                        && !matches!(id.as_str(), "zunder.format" | "zunder.schema")
                        && (*level == depth || id == "zunder.color")
                })
                .map(|(_, _, token)| token.clone())
                .collect();
            if tokens.is_empty() {
                return arg;
            }
            // clap exposes the erased parser through Command. The outer command
            // still owns arity, delimiters and relationships between arguments.
            let literal = Command::new("example").arg(
                Arg::new(arg.get_id().clone())
                    .ignore_case(arg.is_ignore_case_set())
                    .value_parser(arg.get_value_parser().clone()),
            );
            arg.value_parser(move |value: &str| {
                if !tokens.iter().any(|token| token == value) {
                    literal
                        .clone()
                        .try_get_matches_from(["example", "--", value])?;
                }
                Ok::<_, clap::Error>(value.to_owned())
            })
        })
        .mut_subcommands(|child| symbolic(child, depth + 1, placeholders))
}

// Let clap assign words before checking a symbolic example or completing a
// partial line. Only the final App check runs the tool's value parsers.
#[doc(hidden)]
pub fn argument_structure(
    command: &Command,
    words: &[impl Into<OsString> + Clone],
) -> Option<ArgMatches> {
    fn structure(cmd: Command) -> Command {
        cmd.ignore_errors(true)
            .mut_args(|arg| {
                if arg.get_action().takes_values() {
                    // Keep one raw value per input word for positional counts.
                    arg.value_delimiter(None)
                        .value_parser(clap::builder::OsStringValueParser::new())
                } else {
                    arg
                }
            })
            .mut_subcommands(structure)
    }

    structure(command.clone())
        .try_get_matches_from(words.iter().cloned())
        .ok()
}

// A command flag changes the owner of the rest of a short cluster.
// Keep the original value slice so examples and completion never re-tokenize it.
#[doc(hidden)]
#[derive(Default)]
pub struct PublicFlags<'a, 'v> {
    pub commands: Vec<&'a Command>,
    pub option: Option<(&'a Arg, Option<&'v str>)>,
}

#[doc(hidden)]
pub fn public_flags<'a, 'v>(mut level: &'a Command, word: &'v str) -> Option<PublicFlags<'a, 'v>> {
    let mut flags = PublicFlags::default();
    if let Some(long) = word.strip_prefix("--") {
        if let Some(child) = level
            .get_subcommands()
            .find(|c| command_flags(c).any(|f| f == word))
        {
            flags.commands.push(child);
            return Some(flags);
        }
        let (name, value) = long
            .split_once('=')
            .map_or((long, None), |(n, v)| (n, Some(v)));
        let arg = level.get_arguments().find(|a| {
            !a.is_hide_set()
                && a.get_long_and_visible_aliases()
                    .is_some_and(|names| names.contains(&name))
        })?;
        if arg.get_action().takes_values() {
            flags.option = Some((arg, value));
        } else if value.is_some() {
            return None;
        }
    } else {
        let mut shorts = word.strip_prefix('-')?.chars();
        while let Some(short) = shorts.next() {
            if let Some(child) = level.get_subcommands().find(|c| {
                !c.is_hide_set()
                    && (c.get_short_flag() == Some(short)
                        || c.get_visible_short_flag_aliases()
                            .any(|alias| alias == short))
            }) {
                level = child;
                flags.commands.push(child);
                continue;
            }
            let arg = level.get_arguments().find(|a| {
                !a.is_hide_set()
                    && a.get_short_and_visible_aliases()
                        .is_some_and(|names| names.contains(&short))
            })?;
            if !arg.get_action().takes_values() {
                continue;
            }
            let rest = shorts.as_str();
            let value = if let Some(value) = rest.strip_prefix('=') {
                Some(value)
            } else if arg.is_require_equals_set() && arg.get_num_args().unwrap().min_values() == 0 {
                continue;
            } else {
                (!rest.is_empty()).then_some(rest)
            };
            flags.option = Some((arg, value));
            break;
        }
    }
    Some(flags)
}

#[doc(hidden)]
pub fn command_flags(child: &Command) -> impl Iterator<Item = String> + '_ {
    let longs = child
        .get_long_flag()
        .into_iter()
        .chain(child.get_visible_long_flag_aliases())
        .map(|name| format!("--{name}"));
    let shorts = child
        .get_short_flag()
        .into_iter()
        .chain(child.get_visible_short_flag_aliases())
        .map(|name| format!("-{name}"));
    longs.chain(shorts).filter(|_| !child.is_hide_set())
}

// Like clap derive, use the empty argument ID to distinguish external data
// even when the name after `--` matches a registered command.
fn registered_subcommand(matches: &ArgMatches) -> Option<(&str, &ArgMatches)> {
    matches
        .subcommand()
        .filter(|(_, child)| !child.contains_id(""))
}

#[derive(Default)]
struct Inherited<'a> {
    globals: Vec<&'a Arg>,
    propagate_version: bool,
    disable_version: bool,
    disable_help: bool,
}

struct ArgumentIds {
    ids: HashSet<Id>,
    children: Vec<Self>,
}

impl ArgumentIds {
    // clap materializes field-level groups only during build. Build the tool
    // without generated flags so a colliding group cannot panic before validation.
    fn check_groups(&self, tool: &mut Command) -> Result<(), String> {
        *tool = scope::with_probes(std::mem::take(tool))
            .disable_help_flag(true)
            .disable_version_flag(true)
            .disable_help_subcommand(true);
        tool.build();
        self.check_level(tool)
    }

    fn check_level(&self, tool: &Command) -> Result<(), String> {
        for group in tool.get_groups() {
            if self.ids.contains(group.get_id()) && group.get_args().next().is_some() {
                return Err(format!("duplicate argument '{}'", group.get_id()));
            }
        }
        for (ids, child) in self.children.iter().zip(tool.get_subcommands()) {
            ids.check_level(child)?;
        }
        Ok(())
    }
}

// clap's debug assertions do not protect optimized binaries.
fn validate<'a>(
    command: &'a Command,
    inherited: &Inherited<'a>,
    tool: &mut Command,
) -> Result<ArgumentIds, String> {
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    let mut flags = HashSet::new();
    let mut add = |flag: String| {
        if flags.insert(flag.clone()) {
            Ok(())
        } else {
            Err(format!("duplicate flag '{flag}'"))
        }
    };
    let disable_help = inherited.disable_help || command.is_disable_help_flag_set();
    if !disable_help {
        ids.insert(Id::from("help"));
        add("--help".into())?;
        add("-h".into())?;
    }
    let local_version = command.get_version().is_some() || command.get_long_version().is_some();
    let has_version = inherited.propagate_version || local_version;
    let propagate_version = inherited.propagate_version || command.is_propagate_version_set();
    if propagate_version && !has_version {
        return Err(format!(
            "no version to propagate from '{}'",
            command.get_name()
        ));
    }
    // clap reports a missing version as disabled too. Supply metadata on a copy
    // to distinguish an explicit opt-out before clap propagates settings.
    let disable_version = inherited.disable_version
        || if local_version {
            command.is_disable_version_flag_set()
        } else {
            (has_version || command.has_subcommands())
                && command.clone().version("").is_disable_version_flag_set()
        };
    if has_version && !disable_version {
        ids.insert(Id::from("version"));
        add("--version".into())?;
        add("-V".into())?;
    }
    let generated = ids.clone();
    for arg in inherited
        .globals
        .iter()
        .copied()
        .chain(command.get_arguments())
    {
        for long in arg
            .get_long()
            .into_iter()
            .chain(arg.get_all_aliases().into_iter().flatten())
        {
            add(format!("--{long}"))?;
        }
        for short in arg
            .get_short()
            .into_iter()
            .chain(arg.get_all_short_aliases().into_iter().flatten())
        {
            add(format!("-{short}"))?;
        }
        if !ids.insert(arg.get_id().clone()) {
            return Err(format!("duplicate argument '{}'", arg.get_id()));
        }
    }
    for group in command.get_groups() {
        if ids.contains(group.get_id()) {
            return Err(format!("duplicate argument '{}'", group.get_id()));
        }
    }

    // Empty groups keep constraints such as conflicts_with valid on the copy.
    // A field joining one during build reveals a collision with a reserved ID.
    let registered = command
        .get_arguments()
        .skip(tool.get_arguments().count())
        .map(|arg| arg.get_id().clone());
    *tool = std::mem::take(tool).groups(registered.chain(generated).map(ArgGroup::new));

    if !command.is_disable_help_subcommand_set() {
        names.insert("help");
    }
    let mut globals = inherited.globals.clone();
    globals.extend(command.get_arguments().filter(|arg| arg.is_global_set()));
    let settings = Inherited {
        globals,
        propagate_version,
        disable_version,
        disable_help,
    };
    let mut children = Vec::new();
    for (child, probe) in command.get_subcommands().zip(tool.get_subcommands_mut()) {
        for name in std::iter::once(child.get_name()).chain(child.get_all_aliases()) {
            if !names.insert(name) {
                return Err(format!("duplicate command or alias '{name}'"));
            }
        }
        for long in child
            .get_long_flag()
            .into_iter()
            .chain(child.get_all_long_flag_aliases())
        {
            add(format!("--{long}"))?;
        }
        for short in child
            .get_short_flag()
            .into_iter()
            .chain(child.get_all_short_flag_aliases())
        {
            add(format!("-{short}"))?;
        }
        children.push(validate(child, &settings, probe)?);
    }
    Ok(ArgumentIds { ids, children })
}
