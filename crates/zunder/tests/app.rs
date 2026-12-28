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

fn capture<C: Subcommand>(app: App<C>, args: &[&str]) -> (ExitCode, String, String) {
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
