use clap::{Arg, ArgAction, ArgMatches, ColorChoice, Command, value_parser};
use std::ffi::OsString;
use zunder_output::Schema;
use zunder_term::{ColorEnv, Palette, Role, Stream, sanitize};

#[derive(Default)]
pub(crate) struct Terminal {
    pub palette: Option<Palette>,
    pub stdout: bool,
    pub stderr: bool,
    truecolor: bool,
    no_color: Option<OsString>,
    force_color: Option<OsString>,
    term: Option<OsString>,
}

impl Terminal {
    pub fn detect(&mut self) {
        if self.palette.is_some() {
            self.no_color = std::env::var_os("NO_COLOR");
            self.force_color = std::env::var_os("FORCE_COLOR");
            self.term = std::env::var_os("TERM");
            self.truecolor = matches!(
                std::env::var("COLORTERM").as_deref(),
                Ok("truecolor" | "24bit")
            );
        }
    }

    pub fn styles(&self, palette: Palette) -> clap::builder::Styles {
        use clap::builder::styling::{Ansi256Color, RgbColor, Styles};
        let style = |crate::BrandColor([r, g, b], index)| {
            if self.truecolor {
                RgbColor(r, g, b).on_default()
            } else {
                Ansi256Color(index).on_default()
            }
        };
        Styles::plain()
            .header(style(palette.accent))
            .usage(style(palette.accent))
            .literal(style(palette.info))
            .placeholder(style(palette.info))
            .error(style(palette.error))
            .invalid(style(palette.error))
            // clap uses valid for required arguments in the diagnostic list.
            .valid(style(palette.info))
    }

    fn env(&self) -> ColorEnv<'_> {
        ColorEnv {
            no_color: self.no_color.as_deref(),
            force_color: self.force_color.as_deref(),
            term: self.term.as_deref(),
        }
    }

    pub fn enabled(&self, choice: ColorChoice, stream: Stream) -> bool {
        let tty = match stream {
            Stream::Stdout => self.stdout,
            Stream::Stderr => self.stderr,
        };
        self.palette.is_some() && permission(choice).enabled(self.env(), tty)
    }
}

fn permission(choice: ColorChoice) -> zunder_term::ColorChoice {
    match choice {
        ColorChoice::Auto => zunder_term::ColorChoice::Auto,
        ColorChoice::Always => zunder_term::ColorChoice::Always,
        ColorChoice::Never => zunder_term::ColorChoice::Never,
    }
}

/// Settings for one invocation. Terminal and reporting code interpret these values.
pub struct Globals {
    terminal: Terminal,
    pub format: String,
    /// Effective JSON representation, absent for non-JSON formats.
    pub schema: Option<Schema>,
    pub color: ColorChoice,
    pub quiet: bool,
    pub verbose: u8,
    pub no_input: bool,
}

pub(crate) fn flags(short_version: bool) -> Vec<Arg> {
    let flag = |id, name| Arg::new(id).long(name).action(ArgAction::Count);
    let mut flags = vec![
        Arg::new("zunder.color")
            .value_name("COLOR")
            .long("color")
            .value_parser(value_parser!(ColorChoice)),
        flag("zunder.quiet", "quiet")
            .short('q')
            .help("Only report errors"),
        flag("zunder.no-input", "no-input").help("Disable prompts"),
    ];
    let verbose = flag("zunder.verbose", "verbose").help("Increase verbosity");
    if short_version {
        flags.push(
            Arg::new("zunder.version")
                .short('v')
                .action(ArgAction::Version)
                .help("Print version"),
        );
        flags.push(verbose);
    } else {
        flags.push(verbose.short('v'));
    }
    flags
}

// Local definitions let clap validate constraints against each command's flags.
pub(crate) fn install(command: Command, flags: &[Arg]) -> Command {
    command
        .args(flags.iter().cloned())
        .mut_subcommands(|child| install(child, flags))
}

impl Globals {
    /// Render a human field. Machine formats keep the original bytes.
    pub fn style(&self, stream: Stream, role: Role, field: &str) -> String {
        if self.format != "human" {
            return field.to_owned();
        }
        match self.terminal.palette {
            Some(palette) if self.terminal.enabled(self.color, stream) => {
                palette.style(role, field, self.terminal.truecolor)
            }
            _ => sanitize(field),
        }
    }

    pub(crate) fn validate<'a>(
        matches: &'a ArgMatches,
        extra: &[(&str, &str)],
        legacy: &[(&str, Schema)],
        placeholders: &[(usize, clap::Id, String)],
    ) -> Result<(&'a ArgMatches, String, Option<Schema>), clap::Error> {
        let mut level = matches;
        let mut path = Vec::new();
        while let Some((name, child)) = crate::registered_subcommand(level) {
            path.push(name);
            level = child;
        }
        // The selected level includes inherited occurrences. Count them only once.
        let quiet = level.get_count("zunder.quiet") > 0;
        let verbose = level.get_count("zunder.verbose");
        if quiet && verbose > 0 {
            return Err(clap::Error::raw(
                clap::error::ErrorKind::ArgumentConflict,
                "--quiet and --verbose cannot be used together\n",
            ));
        }
        let path = path.join(" ");
        let formats: Vec<_> = extra
            .iter()
            .filter_map(|&(command, format)| (command == path).then_some(format))
            .collect();
        let output = zunder_output::Output::Formatted {
            default: "human",
            extra: &formats,
            json: legacy
                .iter()
                .rev()
                .find(|(name, _)| *name == path)
                .map_or(zunder_output::Json::New, |&(_, default)| {
                    zunder_output::Json::Legacy { default }
                }),
        };
        let (format, schema) = output
            .selection(matches, |id, value| {
                placeholders
                    .iter()
                    .any(|(_, arg, token)| arg == id && token == value)
            })
            .map_err(|error| {
                clap::Error::raw(
                    clap::error::ErrorKind::InvalidValue,
                    format!("output format: {}\n", error.message),
                )
            })?;
        Ok((level, format.into(), schema))
    }

    pub(crate) fn resolve(
        matches: &ArgMatches,
        extra: &[(&str, &str)],
        legacy: &[(&str, Schema)],
        terminal: Terminal,
    ) -> Result<Self, clap::Error> {
        let (level, format, schema) = Self::validate(matches, extra, legacy, &[])?;
        Ok(Self {
            terminal,
            format,
            schema,
            color: level
                .get_one::<ColorChoice>("zunder.color")
                .copied()
                .unwrap_or(ColorChoice::Auto),
            quiet: level.get_count("zunder.quiet") > 0,
            verbose: level.get_count("zunder.verbose"),
            no_input: level.get_count("zunder.no-input") > 0,
        })
    }
}

impl<'a> From<&'a Globals> for zunder_term::ReportOptions<'a> {
    fn from(globals: &'a Globals) -> Self {
        Self {
            no_input: globals.no_input,
            json: globals.format == "json",
            quiet: globals.quiet,
            verbose: globals.verbose,
            color: permission(globals.color),
            palette: globals.terminal.palette,
            truecolor: globals.terminal.truecolor,
            color_env: globals.terminal.env(),
            stderr_terminal: globals.terminal.stderr,
            ..Self::default()
        }
    }
}
