use std::{ffi::OsString, process::ExitCode};

use clap::{Arg, ArgAction, ColorChoice, Command, FromArgMatches, Subcommand};
use zunder::{App, Outcome};

#[derive(Subcommand, Debug, PartialEq)]
enum Tool {
    #[command(short_flag = 's')]
    Select {
        #[arg(allow_hyphen_values = true)]
        name: OsString,
        #[command(subcommand)]
        action: Action,
    },
    #[command(short_flag = 'p', short_flag_alias = 'P')]
    Pass {
        #[arg(allow_hyphen_values = true)]
        values: Vec<OsString>,
        #[command(subcommand)]
        action: Option<Action>,
    },
    #[command(subcommand_precedence_over_arg = true)]
    Prefer {
        #[arg(allow_hyphen_values = true)]
        values: Vec<OsString>,
        #[command(subcommand)]
        action: Option<Action>,
    },
    Stop {
        #[arg(value_terminator = "end", allow_hyphen_values = true)]
        values: Vec<OsString>,
        #[command(subcommand)]
        action: Option<Action>,
    },
    Trail {
        #[arg(trailing_var_arg = true)]
        values: Vec<OsString>,
        #[command(subcommand)]
        action: Option<Action>,
    },
    #[command(short_flag = 'o')]
    Options {
        #[arg(long, num_args = 1.., allow_hyphen_values = true, value_terminator = "end")]
        include: Vec<OsString>,
        #[command(subcommand)]
        action: Option<Action>,
    },
    #[command(short_flag = 'n')]
    Nested {
        #[command(subcommand)]
        command: Nested,
    },
    #[command(allow_missing_positional = true)]
    Pair {
        first: Option<OsString>,
        second: OsString,
        #[command(subcommand)]
        action: Option<Action>,
    },
    #[command(short_flag = 'b')]
    Bulk {
        names: Vec<OsString>,
        #[command(subcommand)]
        action: Option<Action>,
    },
}

#[derive(Subcommand, Debug, PartialEq)]
enum Nested {
    #[command(short_flag = 'p')]
    Pass {
        #[arg(allow_hyphen_values = true)]
        values: Vec<OsString>,
        #[command(subcommand)]
        action: Option<Action>,
    },
}

#[derive(Subcommand, Debug, PartialEq)]
enum Action {
    #[command(alias = "ls", long_flag = "listing", short_flag = 'l')]
    List {
        #[arg(long, conflicts_with = "zunder.json")]
        plain: bool,
        #[arg(long, requires = "zunder.json")]
        envelope: bool,
    },
}

fn compare(args: &[OsString], format: &str, verbose: Option<u8>) {
    // Override the native count when verbosity spans levels. Clap's global
    // propagation only keeps one level's occurrences.
    let native = Tool::augment_subcommands(Command::new("probe"))
        .arg(
            Arg::new("zunder.json")
                .long("json")
                .global(true)
                .action(ArgAction::Count),
        )
        .arg(
            Arg::new("verbose")
                .short('v')
                .long("verbose")
                .global(true)
                .action(ArgAction::Count),
        )
        .try_get_matches_from(args)
        .unwrap_or_else(|e| panic!("{args:?}: {e}"));
    let verbose = verbose.unwrap_or_else(|| native.get_count("verbose"));
    let expected = Tool::from_arg_matches(&native).unwrap();
    let mut err = Vec::new();
    let app = App::new("probe", "1", |cmd: Tool, g| {
        assert_eq!(cmd, expected, "{args:?}");
        assert_eq!(g.verbose, verbose, "{args:?}");
        assert_eq!(g.format, format, "{args:?}");
        Outcome::Success(String::new())
    });
    let status = app.run_from(args, Vec::new(), &mut err);
    assert_eq!(
        status,
        ExitCode::SUCCESS,
        "{args:?}: {}",
        String::from_utf8_lossy(&err)
    );
}

#[test]
fn command_names_and_flags_owned_by_values_match_native_clap() {
    for (args, format, verbose) in [
        ("-v select cache list", "human", 1),
        ("-v select --cache list", "human", 1),
        ("-v select -vx ls --verbose", "human", 2),
        ("-v pass one list", "human", 1),
        ("pass one list --json", "human", 0),
        ("-v pass --cache ls --listing -vv", "human", 1),
        ("-v pass one -- list --json", "human", 1),
        ("-v pair one list --verbose", "human", 2),
        ("-v pair one two ls --json", "json", 1),
        ("-v bulk one list", "human", 1),
        ("-v bulk one two", "human", 1),
        ("-v bulk one list -v --json", "json", 2),
        ("-v bulk one -v list --verbose", "human", 3),
        ("-v bulk one --listing --json", "json", 1),
        ("-v bulk one -lv --json", "json", 2),
        ("-v pass one -lv --json", "human", 1),
        ("-v bulk one -- list --json", "human", 1),
        ("-v prefer one ls -vv --json", "json", 3),
        ("-v stop one list --json end list -v", "human", 2),
        ("-v trail one list --json -v", "human", 1),
        ("-v options --include one ls --json end list -v", "human", 2),
    ] {
        let argv = ["probe"]
            .into_iter()
            .chain(args.split_whitespace())
            .map(OsString::from)
            .collect::<Vec<_>>();
        compare(&argv, format, Some(verbose));
    }
}

#[cfg(unix)]
#[test]
fn hyphenated_values_preserve_non_utf8_bytes() {
    use std::os::unix::ffi::OsStringExt;

    for command in ["pass", "select"] {
        compare(
            &[
                "probe".into(),
                "-v".into(),
                command.into(),
                OsString::from_vec(b"-v\xff".to_vec()),
                "list".into(),
            ],
            "human",
            Some(1),
        );
    }
}

#[test]
fn hyphenated_positional_keeps_nested_constraints_and_settings() {
    for args in [
        "--json -sv list --plain",
        "-sv list --plain --json",
        "--json select --cache list --plain",
        "select --cache list --plain --json",
        "select --cache list --envelope",
        "-q select --cache list --verbose",
        "-v select --cache list --quiet",
    ] {
        let mut err = Vec::new();
        let app = App::new("probe", "1", |_: Tool, _| panic!("{args} dispatched"));
        let status = app.run_from(
            ["probe"].into_iter().chain(args.split_whitespace()),
            Vec::new(),
            &mut err,
        );
        assert_eq!(status, ExitCode::from(2), "{args}");
        assert!(!err.is_empty());
    }
    for (args, json, verbose, no_input, color) in [
        (
            "--json select --cache list --envelope",
            true,
            0,
            false,
            ColorChoice::Auto,
        ),
        (
            "select --cache list --envelope --json",
            true,
            0,
            false,
            ColorChoice::Auto,
        ),
        (
            "--no-input --color always -vv select --cache list",
            false,
            2,
            true,
            ColorChoice::Always,
        ),
        (
            "select --cache list --no-input --color always -vv",
            false,
            2,
            true,
            ColorChoice::Always,
        ),
    ] {
        let app = App::new("probe", "1", |cmd: Tool, g| {
            let Tool::Select {
                name,
                action: Action::List { plain, envelope },
            } = cmd
            else {
                panic!("{args}")
            };
            assert_eq!(name, "--cache");
            assert!(!plain);
            assert_eq!(envelope, json);
            assert_eq!(g.format, if json { "json" } else { "human" });
            assert_eq!(g.no_input, no_input);
            assert_eq!(g.verbose, verbose);
            assert_eq!(g.color, color);
            Outcome::Success(String::new())
        });
        let status = app.run_from(
            ["probe"].into_iter().chain(args.split_whitespace()),
            Vec::new(),
            Vec::new(),
        );
        assert_eq!(status, ExitCode::SUCCESS, "{args}");
    }
}

#[test]
fn copied_format_value_cannot_select_a_command() {
    let app = App::new("probe", "1", |cmd: Tool, g| {
        assert!(matches!(cmd, Tool::Prefer { action: None, .. }));
        assert_eq!(g.format, "list");
        Outcome::Success(String::new())
    })
    .format("prefer", "list");
    let status = app.run_from(
        ["probe", "--format", "list", "prefer", "one"],
        Vec::new(),
        Vec::new(),
    );
    assert_eq!(status, ExitCode::SUCCESS);
}

#[test]
fn short_command_clusters_match_native_clap() {
    for args in [
        "-p -v list",
        "-pv list",
        "-px list",
        "-pv list --json",
        "-Pvv list",
        "-vpx list",
        "-vpv list",
        "-v -pv list --json",
        "-p-x list",
        "-sv list",
        "-sv list --verbose",
        "-bv list",
        "-ovv list",
        "-npv list",
        "-n -px list",
        "-np -v list",
    ] {
        let argv = ["probe"]
            .into_iter()
            .chain(args.split_whitespace())
            .map(OsString::from)
            .collect::<Vec<_>>();
        compare(&argv, "human", None);
    }
}

#[cfg(unix)]
#[test]
fn short_commands_preserve_non_utf8_clusters() {
    use std::os::unix::ffi::OsStringExt;

    for cluster in [b"-p\xff".as_slice(), b"-px\xff", b"-npv\xff"] {
        compare(
            &[
                "probe".into(),
                OsString::from_vec(cluster.to_vec()),
                "list".into(),
            ],
            "human",
            None,
        );
    }
}
