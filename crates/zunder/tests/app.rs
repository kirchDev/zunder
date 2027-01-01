use std::process::ExitCode;

use clap::Subcommand;
use zunder::{App, Outcome};

#[derive(Subcommand)]
enum Tool {
    Read { path: std::path::PathBuf },
    Check,
}

#[test]
fn dispatches_a_typed_command_and_renders_the_result() {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = App::new("demo", "1.0", |command: Tool, _| {
        assert!(matches!(command, Tool::Check));
        Outcome::Success("checked\n".into())
    })
    .run_from(["demo", "check"], &mut out, &mut err);
    assert_eq!(status, ExitCode::SUCCESS);
    assert_eq!(out, b"checked\n");
    assert!(err.is_empty());
}

fn capture<C>(app: App<C>, args: &[&str]) -> (ExitCode, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = app.run_from(args, &mut out, &mut err);
    (
        status,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[test]
fn routes_completed_results_and_diagnostics_to_separate_streams() {
    for (outcome, status, stdout, stderr) in [
        (Outcome::Finding("drift\n".into()), 1, "drift\n", ""),
        (Outcome::Error("unreadable\n".into()), 2, "", "unreadable\n"),
        (
            Outcome::Abort("interrupted\n".into()),
            130,
            "",
            "interrupted\n",
        ),
    ] {
        let app = App::new("demo", "1.0", |_: Tool, _| outcome);
        assert_eq!(
            capture(app, &["demo", "check"]),
            (ExitCode::from(status), stdout.into(), stderr.into())
        );
    }
}

fn no_dispatch<'a>() -> App<'a, Tool> {
    App::new("demo", "1.0", |_, _| panic!("unexpected domain dispatch"))
}

#[test]
fn help_and_version_succeed_but_incomplete_invocations_fail_without_dispatch() {
    for flag in ["--help", "--version"] {
        let (status, out, err) = capture(no_dispatch(), &["demo", flag]);
        assert_eq!(status, ExitCode::SUCCESS);
        assert!(out.contains(if flag == "--help" { "check" } else { "1.0" }));
        assert!(err.is_empty());
    }
    for args in [
        &["demo"][..],
        &["demo", "read"],
        &["demo", "check", "--bad"],
    ] {
        let (status, out, err) = capture(no_dispatch(), args);
        assert_eq!(status, ExitCode::from(2));
        assert!(out.is_empty() && !err.is_empty());
    }
}

#[test]
fn enabled_builtins_dispatch_with_the_same_tree_as_help() {
    use zunder::Builtin::*;
    for (builtin, name) in [
        (Completion, "completion"),
        (Info, "info"),
        (SelfUpdate, "self-update"),
    ] {
        let app = || {
            no_dispatch().builtin(builtin, |tree, _| {
                assert!(tree.find_subcommand("read").is_some());
                assert!(tree.find_subcommand(name).is_some());
                Outcome::Success("built-in\n".into())
            })
        };
        assert!(capture(app(), &["demo", "--help"]).1.contains(name));
        assert!(!capture(no_dispatch(), &["demo", "--help"]).1.contains(name));
        assert_eq!(
            capture(app(), &["demo", name]),
            (ExitCode::SUCCESS, "built-in\n".into(), "".into())
        );
    }
}

fn rejected<C: Subcommand>(app: App<C>, args: &[&str], reason: &str) {
    let (status, out, err) = capture(app, args);
    assert_eq!(status, ExitCode::from(2), "{args:?} {out} {err}");
    assert!(
        out.is_empty() && err.contains(reason),
        "{args:?} {out} {err}"
    );
}

#[test]
fn command_collisions_are_checked_before_any_dispatch() {
    use zunder::Builtin;
    #[derive(Subcommand)]
    enum Custom {
        #[command(alias = "info")]
        SelfUpdate,
    }

    let tool = || {
        App::new("demo", "1.0", |_: Custom, _| {
            Outcome::Success("custom".into())
        })
    };
    assert_eq!(capture(tool(), &["demo", "self-update"]).1, "custom");
    for (builtin, name) in [
        (Builtin::Info, "info"),
        (Builtin::SelfUpdate, "self-update"),
    ] {
        rejected(
            tool().builtin(builtin, |_, _| panic!()),
            &["demo", name],
            name,
        );
    }
    rejected(
        no_dispatch()
            .builtin(Builtin::Info, |_, _| panic!())
            .builtin(Builtin::Info, |_, _| panic!()),
        &["demo", "check"],
        "info",
    );

    #[derive(Subcommand)]
    enum Duplicate {
        #[command(alias = "shared")]
        One,
        #[command(visible_alias = "shared")]
        Two,
    }
    rejected(
        App::new("demo", "1.0", |_: Duplicate, _| panic!()),
        &["demo", "one"],
        "shared",
    );
}

#[test]
fn globals_reach_the_selected_handler_on_either_side_and_reset_between_calls() {
    use zunder::{Builtin, Globals};
    let flags = [
        "--format",
        "json",
        "--json",
        "--color",
        "always",
        "-v",
        "--verbose",
        "--no-input",
    ];
    for args in [
        [&["demo"][..], &flags, &["check"]].concat(),
        [&["demo", "check"][..], &flags].concat(),
        [&["demo"][..], &flags[..6], &["info"], &flags[6..]].concat(),
    ] {
        let verify = |g: &Globals| {
            assert_eq!(g.format, "json");
            assert_eq!(g.color, clap::ColorChoice::Always);
            assert!(g.no_input && !g.quiet);
            assert_eq!(g.verbose, 2);
            Outcome::Success("seen".into())
        };
        let app = App::new("demo", "1.0", |_: Tool, g| verify(g))
            .builtin(Builtin::Info, |_, g| verify(g));
        assert_eq!(capture(app, &args).1, "seen");
    }
    let app = App::new("demo", "1.0", |_: Tool, g| {
        assert_eq!(g.format, "human");
        assert_eq!(g.color, clap::ColorChoice::Auto);
        assert!(!g.no_input && g.quiet);
        assert_eq!(g.verbose, 0);
        Outcome::Success(String::new())
    });
    assert_eq!(
        capture(app, &["demo", "check", "--quiet"]).0,
        ExitCode::SUCCESS
    );
}

#[test]
fn rejects_conflicting_globals_even_across_levels_and_repetitions() {
    for (a, b, message) in [
        ("--json", "--format=human", "format"),
        ("--format=json", "--format=human", "format"),
        ("-q", "-v", "quiet"),
        ("--verbose", "--quiet", "quiet"),
        ("-qq", "-vv", "quiet"),
    ] {
        for (first, last) in [(a, b), (b, a)] {
            for args in [
                ["demo", first, last, "check"],
                ["demo", first, "check", last],
                ["demo", "check", first, last],
            ] {
                rejected(no_dispatch(), &args, message);
            }
        }
    }
    rejected(no_dispatch(), &["demo", "check", "-qv"], "quiet");
}

#[test]
fn accepts_only_shared_or_command_specific_formats() {
    for args in [
        &["demo", "--json", "check", "--format=json"][..],
        &["demo", "--format=json", "check", "--json"],
        &["demo", "--format=csv", "check", "--format", "csv"],
    ] {
        let app = App::new("demo", "1.0", |_: Tool, g| {
            Outcome::Success(g.format.clone())
        })
        .format("check", "csv");
        let expected = if args.contains(&"csv") { "csv" } else { "json" };
        assert_eq!(capture(app, args).1, expected);
    }
    rejected(
        no_dispatch().format("check", "csv"),
        &["demo", "--format=csv", "read", "path"],
        "format",
    );
    rejected(
        no_dispatch(),
        &["demo", "check", "--format=unknown"],
        "format",
    );
}

#[test]
fn flag_collisions_include_nested_and_hidden_aliases() {
    #[derive(Subcommand)]
    enum Nested {
        Run {
            #[arg(long, alias = "json")]
            structured: bool,
        },
    }
    #[derive(Subcommand)]
    enum Shadow {
        #[command(subcommand)]
        Repo(Nested),
    }
    #[derive(Subcommand)]
    enum Short {
        Run {
            #[arg(short = 'x', short_alias = 'v')]
            extra: bool,
        },
    }
    #[derive(Subcommand)]
    enum Long {
        Run {
            #[arg(long)]
            quiet: bool,
        },
    }
    rejected(
        App::new("demo", "1.0", |_: Shadow, _| panic!()),
        &["demo", "repo", "run"],
        "--json",
    );
    rejected(
        App::new("demo", "1.0", |_: Short, _| panic!()),
        &["demo", "run"],
        "-v",
    );
    rejected(
        App::new("demo", "1.0", |_: Long, _| panic!()),
        &["demo", "run"],
        "--quiet",
    );
}

#[test]
fn short_version_leaves_long_verbose_for_the_command() {
    #[derive(Subcommand)]
    enum Gis {
        Sync,
    }
    let app = || {
        App::new("gis", "0.13.0", |Gis::Sync, g| {
            assert_eq!(g.verbose, 1);
            Outcome::Success("sync\n".into())
        })
        .short_version()
    };
    assert_eq!(
        capture(app(), &["gis", "-v"]),
        (ExitCode::SUCCESS, "0.13.0\n".into(), String::new())
    );
    for args in [["gis", "--verbose", "sync"], ["gis", "sync", "--verbose"]] {
        assert_eq!(
            capture(app(), &args),
            (ExitCode::SUCCESS, "sync\n".into(), String::new())
        );
    }
    rejected(app(), &["gis", "--quiet", "sync", "--verbose"], "quiet");
}

#[test]
fn bare_invocation_is_explicit_and_never_guesses_a_command() {
    let bumpthis = || {
        App::new("bumpthis", "0.12.0", |_: Tool, _| panic!())
            .bare(|| Outcome::Success(String::new()))
    };
    assert_eq!(
        capture(bumpthis(), &["bumpthis"]),
        (ExitCode::SUCCESS, String::new(), String::new())
    );
    rejected(bumpthis(), &["bumpthis", "read"], "PATH");
    rejected(bumpthis(), &["bumpthis", "--verbose"], "command");
}

#[test]
fn bare_handler_can_opt_into_validated_output_options() {
    let app = || {
        App::new("demo", "1", |_: Tool, _| Outcome::Success("command".into()))
            .bare_with_globals(|globals| Outcome::Success(globals.format.clone()))
    };
    assert_eq!(capture(app(), &["demo", "--json"]).1, "json");
    assert_eq!(capture(app(), &["demo"]).1, "human");
    assert_eq!(capture(app(), &["demo", "check", "--json"]).1, "command");
    assert!(app().check_args(&["demo".into(), "--json".into()]).is_ok());
    rejected(app(), &["demo", "--quiet", "--verbose"], "quiet");
    rejected(app(), &["demo", "read"], "PATH");
}

#[test]
fn clap_exits_can_preserve_a_consumers_diagnostics() {
    let app = || {
        no_dispatch()
            .about("Read the release history")
            .on_parse_error(|error| {
                if error.use_stderr() {
                    Outcome::Error(format!("domain: {:?}", error.kind()))
                } else {
                    Outcome::Success(error.to_string())
                }
            })
    };
    assert!(
        capture(app(), &["demo", "--help"])
            .1
            .contains("Read the release history")
    );
    let (status, out, err) = capture(app(), &["demo", "missing"]);
    assert_eq!(status, ExitCode::from(2));
    assert!(out.is_empty());
    assert_eq!(err, "domain: InvalidSubcommand");
}

#[test]
fn builder_commands_use_the_same_global_policy_and_single_dispatch() {
    use clap::{Arg, Command};
    let cli = Command::new("demo")
        .version("1")
        .subcommand(Command::new("inspect").arg(Arg::new("path").required(true)));
    let app = App::from_command(cli, |matches, globals| {
        let ("inspect", sub) = matches.subcommand().unwrap() else {
            panic!()
        };
        assert_eq!(sub.get_one::<String>("path").unwrap(), "repo");
        assert!(globals.no_input);
        Outcome::Success(globals.format.clone())
    });
    assert_eq!(
        capture(app, &["demo", "--json", "inspect", "repo", "--no-input"]).1,
        "json"
    );
    let duplicate = Command::new("demo").arg(Arg::new("custom").long("json"));
    let app = App::from_command(duplicate, |_, _| unreachable!());
    assert!(app.command().unwrap_err().contains("duplicate flag"));
}

#[cfg(unix)]
#[test]
fn preserves_non_utf8_path_bytes() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let raw = OsStr::from_bytes(b"file-\xff");
    let app = App::new("demo", "1.0", |command: Tool, _| {
        let Tool::Read { path } = command else {
            panic!()
        };
        assert_eq!(path.as_os_str().as_bytes(), raw.as_bytes());
        Outcome::Success(String::new())
    });
    let args = [OsStr::new("demo"), OsStr::new("read"), raw];
    assert_eq!(
        app.run_from(args, Vec::new(), Vec::new()),
        ExitCode::SUCCESS
    );
}

#[test]
fn forwarding_preserves_external_arguments_as_data() {
    use std::ffi::OsString;
    #[derive(Subcommand)]
    enum Forward {
        #[command(external_subcommand)]
        Other(Vec<OsString>),
    }
    let app = App::new("demo", "1.0", |Forward::Other(args), globals| {
        assert_eq!(args, ["plugin", "--quiet"]);
        assert_eq!(globals.verbose, 1);
        assert!(!globals.quiet);
        Outcome::Success("forwarded".into())
    });
    assert_eq!(
        capture(app, &["demo", "-v", "plugin", "--quiet"]).1,
        "forwarded"
    );
}

#[test]
fn flag_collisions_include_propagated_version() {
    #[derive(Subcommand)]
    enum ToolVersion {
        Sync {
            #[arg(short = 'V')]
            verify: bool,
        },
    }
    rejected(
        App::new("gis", "0.13.0", |_: ToolVersion, _| panic!()).short_version(),
        &["gis", "sync"],
        "-V",
    );
}

#[test]
fn separator_forwards_registered_names_as_external_data() {
    use std::ffi::OsString;
    #[derive(Subcommand)]
    enum Forward {
        #[command(alias = "r")]
        Read,
        #[command(external_subcommand)]
        Other(Vec<OsString>),
    }
    for name in ["plugin", "info", "read", "r"] {
        let app = App::new("demo", "1.0", |command: Forward, globals| {
            let Forward::Other(args) = command else {
                panic!("unexpected domain command");
            };
            assert_eq!(args, [name, "--quiet"]);
            assert!(!globals.quiet);
            Outcome::Success("forwarded".into())
        })
        .builtin(zunder::Builtin::Info, |_, _| panic!("unexpected built-in"));
        assert_eq!(
            capture(app, &["demo", "--", name, "--quiet"]),
            (ExitCode::SUCCESS, "forwarded".into(), String::new())
        );
    }
}

#[test]
fn inherited_global_collisions_block_the_whole_tree() {
    #[derive(Subcommand)]
    enum Tool<C: Subcommand> {
        Repo {
            #[arg(
                long = "target",
                alias = "dest",
                short = 't',
                short_alias = 'd',
                global = true
            )]
            parent: Option<String>,
            #[command(subcommand)]
            action: C,
        },
    }
    #[derive(Subcommand)]
    enum Direct {
        List {
            #[arg(long = "target")]
            child: Option<String>,
        },
    }
    #[derive(Subcommand)]
    enum Alias {
        List {
            #[arg(long = "dest")]
            child: Option<String>,
        },
    }
    #[derive(Subcommand)]
    enum Short {
        List {
            #[arg(short = 'd')]
            child: Option<String>,
        },
    }
    fn check<C: Subcommand>(flag: &str) {
        for args in [
            &["demo", "repo", flag, "production", "list"][..],
            &["demo", "repo", "list", flag, "production"],
            &["demo", "info"],
        ] {
            let app = App::new("demo", "1.0", |_: Tool<C>, _| panic!("domain {args:?}"))
                .builtin(zunder::Builtin::Info, |_, _| panic!("built-in {args:?}"));
            rejected(app, args, flag);
        }
    }
    check::<Direct>("--target");
    check::<Alias>("--dest");
    check::<Short>("-d");
}

#[test]
fn generated_version_id_blocks_dispatch_even_on_other_commands() {
    #[derive(Subcommand)]
    enum Tool {
        Install { version: String },
    }
    let install = &["demo", "install", "1.2.3"];
    let app = App::new("demo", "1.0", |Tool::Install { version }, _| {
        Outcome::Success(version)
    });
    assert_eq!(capture(app, install).1, "1.2.3");

    for args in [&install[..], &["demo", "info"]] {
        let app = App::new("demo", "1.0", |_: Tool, _| panic!("domain"))
            .short_version()
            .builtin(zunder::Builtin::Info, |_, _| panic!("built-in"));
        rejected(app, args, "version");
    }
}

#[test]
fn generated_ids_are_independent_of_option_spelling() {
    #[derive(Subcommand)]
    enum Version {
        Install {
            #[arg(long = "target-version")]
            version: String,
        },
    }
    #[derive(Subcommand)]
    enum Renamed {
        Install {
            #[arg(long = "target-version")]
            requested: String,
        },
    }
    let args = &["demo", "install", "--target-version", "1.2.3"];
    let valid = App::new("demo", "1.0", |Renamed::Install { requested }, _| {
        Outcome::Success(requested)
    });
    assert_eq!(capture(valid.short_version(), args).1, "1.2.3");
    rejected(
        App::new("demo", "1.0", |_: Version, _| panic!()).short_version(),
        args,
        "version",
    );
}

#[test]
fn generated_help_id_blocks_dispatch() {
    #[derive(Subcommand)]
    enum Tool {
        Read { help: String },
    }
    rejected(
        App::new("demo", "1.0", |_: Tool, _| panic!()),
        &["demo", "read", "notes"],
        "help",
    );
}

#[test]
fn disabling_version_leaves_uppercase_v_to_the_tool() {
    #[derive(Subcommand)]
    enum Tool {
        #[command(disable_version_flag = true)]
        Install {
            package: String,
            #[arg(short = 'V')]
            verify: bool,
        },
    }
    let app = || {
        App::new("demo", "1.0", |Tool::Install { package, verify }, _| {
            assert!(verify);
            Outcome::Success(package)
        })
        .short_version()
        .builtin(zunder::Builtin::Info, |_, _| {
            Outcome::Success("info".into())
        })
    };
    for (args, expected) in [
        (&["demo", "install", "widget", "-V"][..], "widget"),
        (&["demo", "install", "-v"], "1.0\n"),
        (&["demo", "-v"], "1.0\n"),
        (&["demo", "info"], "info"),
    ] {
        assert_eq!(
            capture(app(), args),
            (ExitCode::SUCCESS, expected.into(), String::new())
        );
    }
}

#[test]
fn explicit_version_settings_reach_nested_commands() {
    #[derive(Subcommand)]
    enum Tool {
        #[command(long_version = "2.0", propagate_version = true, subcommand)]
        Repo(Action),
    }
    #[derive(Subcommand)]
    enum Action {
        Install { version: String },
    }
    rejected(
        App::new("demo", "1.0", |_: Tool, _| panic!()),
        &["demo", "repo", "install", "1.2.3"],
        "version",
    );
}

#[test]
fn long_version_alone_reserves_its_flag() {
    #[derive(Subcommand)]
    enum Tool {
        #[command(long_version = "2.0")]
        Install {
            #[arg(short = 'V')]
            verify: bool,
        },
    }
    rejected(
        App::new("demo", "1.0", |_: Tool, _| panic!()),
        &["demo", "install", "-V"],
        "-V",
    );
}

#[test]
fn disabled_generated_flags_leave_nested_ids_and_spellings_available() {
    #[derive(Subcommand)]
    enum Tool {
        #[command(subcommand, disable_version_flag = true, disable_help_flag = true)]
        Repo(Action),
    }
    #[derive(Subcommand)]
    enum Action {
        Install {
            #[arg(long)]
            version: String,
            #[arg(short, long)]
            help: bool,
        },
    }
    let app = App::new(
        "demo",
        "1.0",
        |Tool::Repo(Action::Install { version, help }), _| {
            assert!(help);
            Outcome::Success(version)
        },
    );
    let args = &["demo", "repo", "install", "--version", "1.2.3", "-h"];
    assert_eq!(capture(app.short_version(), args).1, "1.2.3");
}

#[test]
fn generated_version_id_cannot_be_an_argument_group() {
    #[derive(clap::Args)]
    #[group(id = "version")]
    struct Options {
        package: String,
    }
    #[derive(Subcommand)]
    enum Tool {
        Install(Options),
    }
    rejected(
        App::new("demo", "1.0", |_: Tool, _| panic!()).short_version(),
        &["demo", "install", "widget"],
        "version",
    );
}

#[test]
fn generated_version_id_conflicts_with_field_groups_before_dispatch() {
    #[derive(Subcommand)]
    enum Tool {
        Install {
            #[arg(long, group = "version")]
            stable: bool,
            #[arg(long, group = "version")]
            latest: bool,
        },
    }

    for args in [
        &["demo", "install", "--latest"][..],
        &["demo", "install", "--help"],
        &["demo", "info"],
    ] {
        let app = App::new("demo", "1.0", |_: Tool, _| panic!("domain"))
            .short_version()
            .builtin(zunder::Builtin::Info, |_, _| panic!("built-in"));
        rejected(app, args, "version");
    }
}

#[test]
fn field_groups_work_without_a_generated_id_conflict() {
    #[derive(Subcommand)]
    enum Ordinary {
        Install {
            #[arg(long, group = "version")]
            latest: bool,
        },
    }
    #[derive(Subcommand)]
    enum Short {
        #[command(disable_version_flag = true)]
        OptOut {
            #[arg(long, group = "version")]
            latest: bool,
        },
        Renamed {
            #[arg(long, group = "channel")]
            latest: bool,
        },
    }

    fn check<C: Subcommand>(name: &str, app: impl Fn() -> App<'static, C>) {
        assert_eq!(capture(app(), &["demo", name, "--latest"]).1, "ok");
        let (status, out, err) = capture(app(), &["demo", name, "--help"]);
        assert_eq!(status, ExitCode::SUCCESS);
        assert!(out.contains("--latest") && err.is_empty());
    }
    check("install", || {
        App::new("demo", "1.0", |_: Ordinary, _| {
            Outcome::Success("ok".into())
        })
    });
    for name in ["opt-out", "renamed"] {
        check(name, || {
            App::new("demo", "1.0", |_: Short, _| Outcome::Success("ok".into())).short_version()
        });
    }
}

#[test]
fn shared_output_options_resolve_once_across_the_command() {
    for (args, format) in [
        (
            vec!["demo", "--output-schema=v1", "check", "--json"],
            "json",
        ),
        (vec!["demo", "check", "--output-schema=legacy"], "human"),
    ] {
        let app = App::new("demo", "1.0", |_: Tool, globals| {
            Outcome::Success(globals.format.clone())
        });
        assert_eq!(
            capture(app, &args),
            (ExitCode::SUCCESS, format.into(), String::new())
        );
    }
    for args in [
        &["demo", "check", "--output-schema=v2"][..],
        &[
            "demo",
            "--output-schema=v1",
            "check",
            "--output-schema=legacy",
        ],
        &["demo", "--json", "check", "--output-schema=legacy"],
    ] {
        rejected(no_dispatch(), args, "output");
    }

    #[derive(Subcommand)]
    enum Shadow {
        Run {
            #[arg(long, alias = "output-schema")]
            schema: String,
        },
    }
    rejected(
        App::new("demo", "1.0", |_: Shadow, _| panic!())
            .builtin(zunder::Builtin::Info, |_, _| panic!()),
        &["demo", "info"],
        "--output-schema",
    );
}

#[test]
fn command_globals_supply_terminal_reporting_and_input_settings() {
    let app = App::new("demo", "1.0", |_: Tool, globals| {
        let options: zunder_term::ReportOptions = globals.into();
        assert_eq!(options.color, zunder_term::ColorChoice::Always);
        assert!(options.no_input && options.json);
        assert_eq!(options.verbose, 2);
        assert!(!options.quiet);
        Outcome::Success("ok".into())
    });
    let args = [
        "demo",
        "-v",
        "--color=always",
        "check",
        "--json",
        "--no-input",
        "-v",
    ];
    assert_eq!(capture(app, &args).1, "ok");
}

#[test]
fn command_constraints_can_reference_registered_globals() {
    #[derive(Subcommand)]
    enum Tool {
        #[command(alias = "go", long_flag = "run", short_flag = 'r')]
        Run {
            #[arg(long, conflicts_with = "zunder.json")]
            plain: bool,
            #[arg(long, conflicts_with = "zunder.no-input")]
            prompt: bool,
            #[arg(long, requires = "zunder.json")]
            envelope: bool,
        },
    }
    let app = || App::new("demo", "1.0", |_: Tool, _| Outcome::Success("ok".into()));
    assert_eq!(capture(app(), &["demo", "run", "--plain"]).1, "ok");
    for (flag, conflict) in [("--json", "--plain"), ("--no-input", "--prompt")] {
        for args in [
            ["demo", "run", conflict, flag],
            ["demo", flag, "run", conflict],
        ] {
            rejected(App::new("demo", "1.0", |_: Tool, _| panic!()), &args, flag);
        }
    }
    rejected(app(), &["demo", "run", "--envelope"], "--json");
    let args = ["demo", "--format", "run", "run"];
    assert_eq!(capture(app().format("run", "run"), &args).1, "ok");
    for args in [
        ["demo", "run", "--envelope", "--json"],
        ["demo", "--json", "run", "--envelope"],
        ["demo", "--json", "go", "--envelope"],
        ["demo", "--json", "--run", "--envelope"],
        ["demo", "--json", "-r", "--envelope"],
    ] {
        assert_eq!(capture(app(), &args).1, "ok");
    }
}

#[test]
fn field_groups_cannot_shadow_registered_globals() {
    #[derive(Subcommand)]
    enum Tool {
        Run {
            #[arg(long, group = "zunder.json")]
            plain: bool,
        },
    }
    rejected(
        App::new("demo", "1.0", |_: Tool, _| panic!())
            .builtin(zunder::Builtin::Info, |_, _| panic!()),
        &["demo", "info"],
        "zunder.json",
    );
}

#[test]
fn nested_propagation_can_inherit_the_root_version() {
    #[derive(Subcommand)]
    enum Tool {
        #[command(subcommand, propagate_version = true)]
        Repo(Action),
    }
    #[derive(Subcommand)]
    enum Action {
        List,
    }
    let app = || {
        App::new("demo", "1.0", |Tool::Repo(Action::List), _| {
            Outcome::Success("listed".into())
        })
        .short_version()
        .builtin(zunder::Builtin::Info, |_, _| {
            Outcome::Success("info".into())
        })
    };
    assert_eq!(capture(app(), &["demo", "repo", "list"]).1, "listed");
    assert_eq!(capture(app(), &["demo", "info"]).1, "info");
}

#[test]
fn completed_status_survives_closed_stdout_but_not_other_delivery_errors() {
    use std::io::{self, ErrorKind, Write};

    struct Sink {
        kind: ErrorKind,
        on_flush: bool,
    }

    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.on_flush {
                Ok(bytes.len())
            } else {
                Err(self.kind.into())
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(self.kind.into())
        }
    }

    for on_flush in [false, true] {
        let closed = || Sink {
            kind: ErrorKind::BrokenPipe,
            on_flush,
        };
        let args = ["demo", "check"];
        for (outcome, code) in [
            (Outcome::Success("done".into()), 0),
            (Outcome::Finding("drift".into()), 1),
        ] {
            let app = App::new("demo", "1.0", |_: Tool, _| outcome);
            assert_eq!(
                app.run_from(args, closed(), Vec::new()),
                ExitCode::from(code)
            );
        }
        let denied = Sink {
            kind: ErrorKind::PermissionDenied,
            on_flush,
        };
        let app = App::new("demo", "1.0", |_: Tool, _| Outcome::Success("done".into()));
        assert_eq!(app.run_from(args, denied, Vec::new()), ExitCode::from(2));
        let abort = App::new("demo", "1.0", |_: Tool, _| Outcome::Abort("stop".into()));
        assert_eq!(
            abort.run_from(args, Vec::new(), closed()),
            ExitCode::from(2)
        );
    }
}

#[test]
fn global_constraints_follow_the_selected_command() {
    #[derive(Subcommand)]
    enum Commands {
        #[command(short_flag = 'r')]
        Run(Options),
        #[command(alias = "p")]
        Project {
            #[arg(long)]
            local: bool,
            #[arg(short, long, alias = "user")]
            owner: Option<String>,
            #[command(subcommand)]
            action: Action,
        },
    }
    #[derive(Subcommand)]
    enum Action {
        #[command(alias = "ls")]
        List(Options),
    }
    #[derive(clap::Args)]
    struct Options {
        #[arg(long, conflicts_with = "zunder.json")]
        plain: bool,
        #[arg(long, conflicts_with = "zunder.no-input")]
        prompt: bool,
        #[arg(long, requires = "zunder.json")]
        envelope: bool,
    }

    for (path, option, flag) in [
        (&["-vr"][..], "--plain", "--json"),
        (&["project", "--local", "list"], "--plain", "--json"),
        (
            &["project", "--owner", "list", "list"],
            "--prompt",
            "--no-input",
        ),
        (&["p", "-olist", "ls"], "--prompt", "--no-input"),
        (&["p", "--user=list", "ls"], "--plain", "--json"),
    ] {
        for args in [
            [&["demo", flag][..], path, &[option]].concat(),
            [&["demo"][..], path, &[option, flag]].concat(),
        ] {
            rejected(
                App::new("demo", "1.0", |_: Commands, _| panic!()),
                &args,
                flag,
            );
        }
    }

    let invalid = App::new("demo", "1.0", |_: Commands, _| panic!());
    let (status, out, err) = capture(invalid, &["demo", "-vr-json", "--envelope"]);
    assert_eq!(status, ExitCode::from(2));
    assert!(out.is_empty() && !err.is_empty());

    for args in [
        &["demo", "--json", "p", "--owner", "list", "ls", "--envelope"][..],
        &["demo", "p", "--owner", "list", "ls", "--envelope", "--json"],
        &["demo", "p", "-olist", "--json", "ls", "--envelope"],
    ] {
        let app = App::new("demo", "1.0", |command: Commands, globals| {
            let Commands::Project {
                owner,
                action: Action::List(options),
                ..
            } = command
            else {
                panic!("unexpected command")
            };
            assert!(options.envelope);
            assert_eq!(owner.as_deref(), Some("list"));
            Outcome::Success(globals.format.clone())
        });
        assert_eq!(
            capture(app, args),
            (ExitCode::SUCCESS, "json".into(), String::new())
        );
    }
    let app = App::new("demo", "1.0", |_: Commands, _| panic!());
    rejected(
        app,
        &["demo", "p", "--owner", "list", "ls", "--envelope"],
        "--json",
    );
}

#[test]
fn parent_constraints_see_leaf_flags_but_not_forwarded_data() {
    #[derive(Subcommand)]
    enum Tool {
        Project {
            #[arg(long, conflicts_with = "zunder.json")]
            plain: bool,
            #[arg(long, requires = "zunder.no-input")]
            batch: bool,
            #[command(subcommand)]
            action: Action,
        },
    }
    #[derive(Subcommand)]
    enum Action {
        List {
            #[arg(trailing_var_arg = true)]
            rest: Vec<String>,
        },
        Files {
            names: Vec<String>,
        },
        #[command(external_subcommand)]
        Other(Vec<String>),
    }
    let app = || {
        App::new("demo", "1.0", |Tool::Project { action, .. }, globals| {
            let rest = match action {
                Action::List { rest } => rest,
                Action::Other(rest) => rest,
                Action::Files { names } => names,
            };
            Outcome::Success(format!("{} {} {rest:?}", globals.verbose, globals.no_input))
        })
    };
    rejected(
        app(),
        &["demo", "project", "--plain", "list", "--json"],
        "--json",
    );
    rejected(app(), &["demo", "project", "--batch", "list"], "--no-input");
    rejected(
        app(),
        &["demo", "project", "--plain", "files", "a", "b", "--json"],
        "--json",
    );
    assert_eq!(
        capture(
            app(),
            &[
                "demo",
                "-v",
                "project",
                "--batch",
                "-v",
                "list",
                "--no-input",
                "-v"
            ]
        )
        .1,
        "3 true []"
    );
    for path in [
        &["list", "--", "plugin"][..],
        &["list", "plugin"],
        &["plugin"],
    ] {
        let args = [&["demo", "project", "--plain"][..], path, &["--json"]].concat();
        assert_eq!(capture(app(), &args).1, r#"0 false ["plugin", "--json"]"#);
    }
    let (status, out, err) = capture(app(), &["demo", "--json", "project", "help", "list"]);
    assert_eq!(status, ExitCode::SUCCESS, "{err}");
    assert!(out.contains("Usage:"));
}

#[cfg(unix)]
#[test]
fn short_commands_preserve_os_values_and_reject_malformed_clusters() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

    #[derive(Subcommand)]
    enum Tool {
        #[command(short_flag = 'r')]
        Run {
            #[arg(short = 'o', requires = "zunder.json")]
            owner: std::ffi::OsString,
        },
    }
    let app = || {
        App::new("demo", "1.0", |Tool::Run { owner }, globals| {
            assert_eq!(owner.as_bytes(), b"list-\xff");
            assert_eq!(globals.verbose, 1);
            Outcome::Success("ok".into())
        })
    };
    let args = |cluster| {
        [
            OsStr::new("demo"),
            OsStr::new("--json"),
            OsStr::from_bytes(cluster),
        ]
    };
    assert_eq!(
        app().run_from(args(b"-vrolist-\xff"), Vec::new(), Vec::new()),
        ExitCode::SUCCESS
    );
    assert_eq!(
        app().run_from(args(b"-vr\xff"), Vec::new(), Vec::new()),
        ExitCode::from(2)
    );
}

#[test]
fn inferred_commands_and_options_preserve_global_constraints_and_settings() {
    #[derive(Subcommand)]
    enum Tool {
        #[command(infer_subcommands = true, infer_long_args = true)]
        Project {
            #[arg(long, aliases = ["nearby", "nearest"])]
            local: bool,
            #[command(subcommand)]
            action: Action,
        },
    }
    #[derive(Subcommand)]
    enum Action {
        #[command(aliases = ["show", "show-all"])]
        List {
            #[arg(long, conflicts_with = "zunder.json")]
            plain: bool,
            #[arg(long, requires = "zunder.json")]
            envelope: bool,
        },
        Link,
    }

    for path in [
        &["project", "list"][..],
        &["project", "--local", "list"],
        &["project", "lis"],
        &["project", "--loc", "list"],
        &["project", "--nea", "sho"],
    ] {
        let invalid = || App::new("demo", "1.0", |_: Tool, _| panic!("{path:?} dispatched"));
        for args in [
            [&["demo", "--json"][..], path, &["--plain"]].concat(),
            [&["demo"][..], path, &["--plain", "--json"]].concat(),
            [&["demo"][..], path, &["--envelope"]].concat(),
            [&["demo", "-q"][..], path, &["--verbose"]].concat(),
        ] {
            let (status, out, err) = capture(invalid(), &args);
            assert_eq!(status, ExitCode::from(2), "{args:?}");
            assert!(out.is_empty() && !err.is_empty());
        }

        let flags = &["--json", "--no-input", "--color", "always", "-vv"];
        for args in [
            [&["demo"][..], flags, path, &["--envelope"]].concat(),
            [&["demo"][..], path, &["--envelope"], flags].concat(),
        ] {
            let app = App::new("demo", "1.0", |Tool::Project { local, action }, globals| {
                assert_eq!(local, path.len() == 3);
                assert!(matches!(
                    action,
                    Action::List {
                        plain: false,
                        envelope: true
                    }
                ));
                assert_eq!(globals.format, "json");
                assert!(globals.no_input);
                assert_eq!(globals.color, clap::ColorChoice::Always);
                assert_eq!(globals.verbose, 2);
                Outcome::Success("listed".into())
            });
            assert_eq!(
                capture(app, &args),
                (ExitCode::SUCCESS, "listed".into(), String::new()),
                "{args:?}"
            );
        }
    }

    for args in [
        &["demo", "--json", "project", "li"][..],
        &["demo", "project", "--n", "list"],
    ] {
        let invalid = App::new("demo", "1.0", |_: Tool, _| panic!());
        let (status, out, err) = capture(invalid, args);
        assert_eq!(status, ExitCode::from(2));
        assert!(out.is_empty() && !err.is_empty());
    }
}

#[test]
fn inferred_help_and_leaf_options_use_their_own_scope() {
    #[derive(Subcommand)]
    enum Tool {
        #[command(infer_subcommands = true, infer_long_args = true)]
        Project {
            #[arg(long, requires = "zunder.json")]
            batch: bool,
            #[command(subcommand)]
            action: Action,
        },
        Exact {
            #[arg(long, requires = "zunder.json")]
            batch: bool,
            #[command(subcommand)]
            action: Action,
        },
    }
    #[derive(Subcommand)]
    enum Action {
        #[command(infer_long_args = true)]
        List {
            #[arg(long)]
            justify: bool,
        },
        Show {
            #[arg(last = true)]
            path: String,
        },
    }
    let app = || {
        App::new("demo", "1.0", |_: Tool, g| {
            Outcome::Success(g.format.clone())
        })
    };
    let (status, out, err) = capture(app(), &["demo", "project", "hel", "list"]);
    assert_eq!(status, ExitCode::SUCCESS, "{err}");
    assert!(out.contains("Usage:"));
    assert_eq!(
        capture(app(), &["demo", "exact", "--batch", "list", "--js"]).1,
        "json"
    );
    assert_eq!(
        capture(app(), &["demo", "project", "--js", "lis"]).1,
        "json"
    );
}

#[test]
fn disabled_inference_keeps_command_prefixes_as_data() {
    #[derive(Subcommand)]
    enum Tool {
        #[command(subcommand)]
        Project(Action),
        Select {
            name: Option<String>,
            #[command(subcommand)]
            action: Option<Action>,
        },
    }
    #[derive(Subcommand)]
    enum Action {
        List,
        #[command(external_subcommand)]
        Other(Vec<String>),
    }
    let app = || {
        App::new("demo", "1.0", |command: Tool, g| {
            assert_eq!(g.verbose, 1);
            match command {
                Tool::Project(Action::Other(args)) => assert_eq!(args, ["lis", "--quiet"]),
                Tool::Select { name, action: None } => assert_eq!(name.as_deref(), Some("lis")),
                _ => panic!("unexpected command"),
            }
            Outcome::Success("ok".into())
        })
    };
    assert_eq!(
        capture(app(), &["demo", "-v", "project", "lis", "--quiet"]).1,
        "ok"
    );
    assert_eq!(capture(app(), &["demo", "-v", "select", "lis"]).1, "ok");
}

#[test]
fn inference_never_replays_a_tool_value_parser() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static PARSES: AtomicUsize = AtomicUsize::new(0);

    fn parse_owner(value: &str) -> Result<String, String> {
        PARSES.fetch_add(1, Ordering::SeqCst);
        Ok(value.into())
    }

    #[derive(Subcommand)]
    enum Tool {
        #[command(infer_long_args = true, infer_subcommands = true)]
        Project {
            #[arg(long, global = true, value_parser = parse_owner, conflicts_with = "zunder.quiet")]
            owner: Option<String>,
            #[command(subcommand)]
            action: Action,
        },
    }
    #[derive(Subcommand)]
    enum Action {
        #[command(long_flag = "listing", long_flag_alias = "display")]
        List,
    }
    let app = App::new(
        "demo",
        "1.0",
        |Tool::Project {
             owner,
             action: Action::List,
         },
         g| {
            assert_eq!(owner.as_deref(), Some("lis"));
            assert_eq!(g.verbose, 3);
            Outcome::Success("ok".into())
        },
    );
    let args = [
        "demo", "-v", "project", "--ow", "lis", "--verb", "--dis", "-v",
    ];
    let (status, out, err) = capture(app, &args);
    assert_eq!(status, ExitCode::SUCCESS, "{err}");
    assert_eq!(out, "ok");
    assert_eq!(PARSES.load(Ordering::SeqCst), 1);
}

#[test]
fn legacy_json_is_scoped_to_the_registered_command() {
    use zunder::output::Schema;
    for (args, expected) in [
        (vec!["demo", "check", "--json"], Some(Schema::Legacy)),
        (
            vec!["demo", "--output-schema=v1", "check", "--json"],
            Some(Schema::V1),
        ),
        (vec!["demo", "check", "--output-schema=legacy"], None),
    ] {
        let app = App::new("demo", "1", |_: Tool, globals| {
            assert_eq!(globals.schema, expected);
            Outcome::Success(String::new())
        })
        .legacy_json("check", Schema::Legacy);
        assert_eq!(capture(app, &args).0, ExitCode::SUCCESS);
    }
    let app =
        App::new("demo", "1", |_: Tool, _| unreachable!()).legacy_json("check", Schema::Legacy);
    assert_eq!(
        capture(
            app,
            &["demo", "read", "file", "--json", "--output-schema=legacy"]
        )
        .0,
        ExitCode::from(2)
    );
}
