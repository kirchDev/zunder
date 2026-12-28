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

// clap propagates only one match for a global option across levels. Keep each
// level's occurrences until we can resolve the entire invocation together.
pub(crate) fn install(command: Command, flags: &[Arg]) -> Command {
    command
        .args(flags.iter().cloned())
        .mut_subcommands(|child| install(child, flags))
}

// clap validates each command before propagating globals. Move a registered
// command ahead of leading framework options so its constraints see them in
// the single parse. Leave tool arguments and external tails untouched.
pub(crate) fn scope_options(root: &Command, args: &mut [std::ffi::OsString]) {
    let mut command = root;
    let mut start = 1;
    let mut i = start;
    while command.has_subcommands() {
        let Some(token) = args.get(i).and_then(|arg| arg.to_str()) else {
            break;
        };
        if let Some(child) = subcommand(command, token) {
            args[start..=i].rotate_right(1);
            start += 1;
            command = child;
        } else if let Some(long) = token.strip_prefix("--") {
            let name = long.split('=').next().unwrap();
            let Some(arg) = root
                .get_arguments()
                .find(|arg| arg.get_long() == Some(name))
            else {
                break;
            };
            if arg.get_action().takes_values() && !long.contains('=') {
                i += 1;
            }
        } else if !token
            .strip_prefix('-')
            .is_some_and(|flags| !flags.is_empty() && flags.chars().all(|c| matches!(c, 'q' | 'v')))
        {
            break;
        }
        i += 1;
    }
}

fn subcommand<'a>(command: &'a Command, token: &str) -> Option<&'a Command> {
    if let Some(long) = token.strip_prefix("--") {
        command.get_subcommands().find(|child| {
            child.get_long_flag() == Some(long)
                || child.get_all_long_flag_aliases().any(|alias| alias == long)
        })
    } else if let Some(short) = token.strip_prefix('-') {
        let short = short.parse::<char>().ok()?;
        command.get_subcommands().find(|child| {
            child.get_short_flag() == Some(short)
                || child
                    .get_all_short_flag_aliases()
                    .any(|alias| alias == short)
        })
    } else {
        command.find_subcommand(token)
    }
}

impl Globals {
    pub(crate) fn resolve(
        matches: &ArgMatches,
        extra: &[(&str, &str)],
    ) -> Result<Self, clap::Error> {
        let mut level = matches;
        let mut path = Vec::new();
        let mut settings = Self {
            format: String::new(),
            color: ColorChoice::Auto,
            quiet: false,
            verbose: 0,
            no_input: false,
        };
        loop {
            if let Some(color) = level.get_one::<ColorChoice>("zunder.color") {
                settings.color = *color;
            }
            settings.quiet |= level.get_count("zunder.quiet") > 0;
            settings.verbose = settings
                .verbose
                .saturating_add(level.get_count("zunder.verbose"));
            settings.no_input |= level.get_count("zunder.no-input") > 0;
            let Some((name, child)) = crate::registered_subcommand(level) else {
                break;
            };
            path.push(name);
            level = child;
        }
        if settings.quiet && settings.verbose > 0 {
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
        settings.format = output
            .format(matches)
            .map_err(|error| {
                clap::Error::raw(
                    clap::error::ErrorKind::InvalidValue,
                    format!("output format: {}\n", error.message),
                )
            })?
            .into();
        Ok(settings)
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
