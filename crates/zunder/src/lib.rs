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

mod globals;
mod info;
mod scope;
pub use globals::Globals;
pub use info::Info;
pub use zunder_config as config;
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

enum BuiltinHandler<'a> {
    Custom(CustomHandler<'a>),
    OfflineInfo(Info<'a>),
}

/// A single invocation of a tool with clap-derived subcommands.
pub struct App<'a, C> {
    command: Command,
    terminal: globals::Terminal,
    short_version: bool,
    bare: Option<Box<dyn FnOnce() -> Outcome + 'a>>,
    formats: Vec<(&'static str, &'static str)>,
    builtins: Vec<(&'static str, BuiltinHandler<'a>)>,
    handler: Handler<'a, C>,
}

impl<'a, C: Subcommand> App<'a, C> {
    pub fn new(
        name: &'static str,
        version: &'static str,
        handler: impl FnOnce(C, &Globals) -> Outcome + 'a,
    ) -> Self {
        Self {
            command: C::augment_subcommands(Command::new(name)).version(version),
            handler: Box::new(handler),
            terminal: globals::Terminal::default(),
            builtins: Vec::new(),
            formats: Vec::new(),
            short_version: false,
            bare: None,
        }
    }

    /// Use the consumer’s generated palette for human output.
    pub fn palette(mut self, palette: Palette) -> Self {
        self.terminal.palette = Some(palette);
        self
    }

    /// Allow an extra format on a canonical command path, such as `repo list`.
    pub fn format(mut self, command: &'static str, format: &'static str) -> Self {
        self.formats.push((command, format));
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
        self.command = self.command.subcommand(info.command());
        self.builtins
            .push(("info", BuiltinHandler::OfflineInfo(info)));
        self
    }

    /// Handle an invocation with just the program name.
    pub fn bare(mut self, handler: impl FnOnce() -> Outcome + 'a) -> Self {
        self.bare = Some(Box::new(handler));
        self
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
        let mut tool = self.command;
        if self.short_version {
            tool = tool.propagate_version(true);
        }
        self.command = globals::install(
            zunder_output::with_output(tool.clone()),
            &globals::flags(self.short_version),
        );
        if let Err(message) = validate(&self.command, &Inherited::default(), &mut tool)
            .and_then(|ids| ids.check_groups(&mut tool))
        {
            return Outcome::Error(format!("error: {message}\n")).render(stdout, stderr);
        }
        let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
        let bare = self.bare.filter(|_| args.len() == 1);
        self.command = self.command.subcommand_required(bare.is_none());
        if let Some(palette) = self.terminal.palette {
            self.command = self.command.styles(self.terminal.styles(palette));
        }
        self.command.build();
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
            .and_then(|mut matches| {
                if let Some(handler) = bare {
                    return Ok(handler().render(&mut stdout, &mut stderr));
                }
                let globals = Globals::resolve(&matches, &self.formats, self.terminal)
                    .map_err(|error| error.with_cmd(&self.command))?;
                let selected = registered_subcommand(&matches).map(|(name, _)| name);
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
                let command = C::from_arg_matches_mut(&mut matches)?;
                Ok((self.handler)(command, &globals).render(&mut stdout, &mut stderr))
            });
        outcome.unwrap_or_else(|error| {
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
