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
        Arg::new("zunder.format")
            .value_name("FORMAT")
            .long("format")
            .action(ArgAction::Append)
            .help("Output format"),
        flag("zunder.json", "json").help("Select JSON output"),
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

impl Globals {
    pub(crate) fn resolve(
        mut level: &ArgMatches,
        mut command: &Command,
        extra: &[(&str, &str)],
    ) -> Result<Self, clap::Error> {
        let mut selected = None;
        let mut path = Vec::new();
        let mut settings = Self {
            format: "human".into(),
            color: ColorChoice::Auto,
            quiet: false,
            verbose: 0,
            no_input: false,
        };
        loop {
            let formats = level
                .get_many::<String>("zunder.format")
                .into_iter()
                .flatten()
                .map(String::as_str);
            let json = (level.get_count("zunder.json") > 0).then_some("json");
            for value in formats.chain(json) {
                if selected.replace(value).is_some_and(|prior| prior != value) {
                    return Err(conflict("conflicting output formats"));
                }
            }
            if let Some(color) = level.get_one::<ColorChoice>("zunder.color") {
                settings.color = *color;
            }
            settings.quiet |= level.get_count("zunder.quiet") > 0;
            settings.verbose = settings
                .verbose
                .saturating_add(level.get_count("zunder.verbose"));
            settings.no_input |= level.get_count("zunder.no-input") > 0;
            let Some((name, child)) = level.subcommand() else {
                break;
            };
            // External subcommands own the remaining OS strings, including flag-like values.
            let Some(next) = command.find_subcommand(name) else {
                break;
            };
            command = next;
            path.push(name);
            level = child;
        }
        if settings.quiet && settings.verbose > 0 {
            return Err(conflict("--quiet and --verbose cannot be used together"));
        }
        if let Some(format) = selected {
            if !matches!(format, "human" | "json")
                && !extra.contains(&(path.join(" ").as_str(), format))
            {
                return Err(clap::Error::raw(
                    clap::error::ErrorKind::InvalidValue,
                    "unsupported output format for this command\n",
                ));
            }
            settings.format = format.into();
        }
        Ok(settings)
    }
}

fn conflict(message: &str) -> clap::Error {
    clap::Error::raw(
        clap::error::ErrorKind::ArgumentConflict,
        format!("{message}\n"),
    )
}
