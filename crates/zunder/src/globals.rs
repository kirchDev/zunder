use clap::{Arg, ArgAction, ArgMatches, ColorChoice, Command, value_parser};

/// Settings for one invocation. Terminal and reporting code interpret these values.
pub struct Globals {
    pub format: String,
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
    pub(crate) fn validate<'a>(
        matches: &'a ArgMatches,
        extra: &[(&str, &str)],
        placeholders: &[(usize, clap::Id, String)],
    ) -> Result<(&'a ArgMatches, String), clap::Error> {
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
            json: zunder_output::Json::New,
        };
        let format = output
            .example_format(matches, |id, value| {
                placeholders
                    .iter()
                    .any(|(_, arg, token)| arg == id && token == value)
            })
            .map_err(|error| {
                clap::Error::raw(
                    clap::error::ErrorKind::InvalidValue,
                    format!("output format: {}\n", error.message),
                )
            })?
            .into();
        Ok((level, format))
    }

    pub(crate) fn resolve(
        matches: &ArgMatches,
        extra: &[(&str, &str)],
    ) -> Result<Self, clap::Error> {
        let (level, format) = Self::validate(matches, extra, &[])?;
        Ok(Self {
            format,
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

impl From<&Globals> for zunder_term::ReportOptions<'_> {
    fn from(globals: &Globals) -> Self {
        Self {
            no_input: globals.no_input,
            json: globals.format == "json",
            quiet: globals.quiet,
            verbose: globals.verbose,
            color: match globals.color {
                ColorChoice::Auto => zunder_term::ColorChoice::Auto,
                ColorChoice::Always => zunder_term::ColorChoice::Always,
                ColorChoice::Never => zunder_term::ColorChoice::Never,
            },
            ..Self::default()
        }
    }
}
