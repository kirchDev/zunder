use std::process::ExitCode;
use zunder::{App, BrandColor, Outcome, Palette, Role, Stream};
use zunder_term::{Level, Reporter};

#[derive(clap::Subcommand)]
enum Tool {
    Read {
        path: String,
    },
    List {
        #[arg(short, long)]
        limit: Option<usize>,
    },
}

const GIS: Palette = Palette {
    accent: BrandColor([56, 189, 248], 75),
    info: BrandColor([1, 2, 3], 0),
    success: BrandColor([4, 5, 6], 255),
    warning: BrandColor([7, 8, 9], 11),
    error: BrandColor([10, 11, 12], 12),
};

fn truecolor() -> bool {
    matches!(
        std::env::var("COLORTERM").as_deref(),
        Ok("truecolor" | "24bit")
    )
}

#[test]
fn human_fields_and_reporter_share_the_palette_only_for_human_output() {
    for (flag, enabled) in [
        ("--color=always", true),
        ("--color=never", false),
        ("--json", false),
    ] {
        let (mut out, mut err, mut logs) = (Vec::new(), Vec::new(), Vec::new());
        let status = App::new("gis", "1.0", |tool, globals| {
            let Tool::Read { path } = tool else {
                panic!("expected read");
            };
            let mut reporter = Reporter::new(&mut logs, globals.into()).unwrap();
            reporter.log(Level::Warn, "message").unwrap();
            let mark = globals.style(Stream::Stdout, Role::Accent, "gis");
            let result = globals.style(Stream::Stdout, Role::Success, &path);
            Outcome::Success(format!("{mark} {result}\n"))
        })
        .palette(GIS)
        .run_from(["gis", flag, "read", "ok"], &mut out, &mut err);
        assert_eq!(status, ExitCode::SUCCESS);
        assert!(err.is_empty());
        if enabled && truecolor() {
            assert_eq!(
                out,
                b"\x1b[38;2;56;189;248mgis\x1b[0m \x1b[38;2;4;5;6mok\x1b[0m\n"
            );
            assert_eq!(logs, b"\x1b[38;2;7;8;9mwarn\x1b[0m: message\n");
        } else if enabled {
            assert_eq!(out, b"\x1b[38;5;75mgis\x1b[0m \x1b[38;5;255mok\x1b[0m\n");
            assert_eq!(logs, b"\x1b[38;5;11mwarn\x1b[0m: message\n");
        } else {
            assert_eq!(out, b"gis ok\n");
            assert_eq!(logs, b"warn: message\n");
        }
    }
}

#[derive(clap::Subcommand)]
#[command(allow_external_subcommands = true)]
enum Commands {
    #[command(flatten)]
    Direct(Tool),
    #[command(subcommand)]
    More(Tool),
    Last {
        #[arg(last = true)]
        path: String,
    },
    Pass {
        #[arg(long, allow_hyphen_values = true)]
        value: String,
    },
}

fn capture(palette: Option<Palette>, args: &[&str]) -> (ExitCode, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut app = App::new("gis", "1.0", |_: Commands, _| panic!("dispatch")).short_version();
    if let Some(palette) = palette {
        app = app.palette(palette);
    }
    let status = app.run_from(args.iter().copied(), &mut out, &mut err);
    (
        status,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[test]
fn clap_uses_the_same_roles_before_dispatch_and_preserves_layout() {
    let [accent, info, error, success] = if truecolor() {
        [
            "38;2;56;189;248",
            "38;2;1;2;3",
            "38;2;10;11;12",
            "38;2;4;5;6",
        ]
    } else {
        ["38;5;75", "38;5;0", "38;5;12", "38;5;255"]
    };
    for args in [
        &["gis", "--color", "always", "--help"][..],
        &["gis", "read", "--color=always", "--help"],
        &["gis", "--color=always", "read"],
        &["gis", "read", "--color", "always", "--bad"],
        &["gis", "--color=always", "--bad"],
    ] {
        let (status, out, err) = capture(Some(GIS), args);
        let plain = capture(None, args);
        assert_eq!(status, plain.0);
        let text = if status == ExitCode::SUCCESS {
            assert!(err.is_empty());
            assert!(out.contains(&format!("\x1b[{accent}mOptions:\x1b[0m")));
            assert!(out.contains(&format!("\x1b[{info}m--color")));
            assert!(out.contains(&format!("\x1b[{info}m<COLOR>")));
            out
        } else {
            assert!(out.is_empty());
            assert!(
                err.contains(&format!("\x1b[{error}merror:\x1b[0m")),
                "{err:?}"
            );
            err
        };
        assert!(
            text.contains(&format!("\x1b[{accent}mUsage:\x1b[0m")),
            "{text:?}"
        );
        let mut stripped = text.clone();
        for code in [accent, info, error, success, "0"] {
            stripped = stripped.replace(&format!("\x1b[{code}m"), "");
        }
        assert_eq!(stripped, plain.1 + &plain.2);
    }
    for args in [
        &["gis", "--color=never", "read", "--help"][..],
        &["gis", "--color=always", "--json", "read"],
        &["gis", "--color=always", "read", "--format=json"],
        &["gis", "--color=always", "-v"],
    ] {
        assert_eq!(capture(Some(GIS), args), capture(None, args));
    }
}

#[test]
fn concurrent_products_keep_separate_choices_and_palettes() {
    let second = Palette {
        accent: BrandColor([255, 135, 95], 209),
        ..GIS
    };
    let gis = std::thread::spawn(|| capture(Some(GIS), &["gis", "--color=always", "--help"]).1);
    let other = capture(Some(second), &["other", "--color=always", "--help"]).1;
    let plain = capture(Some(second), &["other", "--color=never", "--help"]).1;
    let gis = gis.join().unwrap();
    let (a, b) = if truecolor() {
        ("38;2;56;189;248", "38;2;255;135;95")
    } else {
        ("38;5;75", "38;5;209")
    };
    assert!(gis.contains(a) && !gis.contains(b));
    assert!(other.contains(b) && !other.contains(a));
    assert!(!plain.contains('\x1b'));
}

#[test]
fn arguments_cannot_inject_styles_into_branded_errors() {
    let (_, _, err) = capture(Some(GIS), &["gis", "--color=always", "--bad\x1b[95m"]);
    assert!(!err.contains("\x1b[95m"), "{err:?}");
}

#[test]
fn missing_arguments_use_info_in_the_diagnostic_and_usage() {
    let path = GIS.style(Role::Info, "<PATH>", truecolor());
    let error = GIS.style(Role::Error, "error:", truecolor());
    for args in [
        &["gis", "read", "--color=always"][..],
        &["gis", "more", "read", "--color=always"],
    ] {
        let (status, out, err) = capture(Some(GIS), args);
        assert_eq!(status, ExitCode::from(2));
        assert!(out.is_empty());
        assert!(err.starts_with(&error), "{err:?}");
        assert_eq!(err.matches(&path).count(), 2, "{err:?}");
    }
}

#[test]
fn unknown_flags_do_not_hide_explicit_output_options() {
    for (selector, colored) in [
        (&["--color", "always"][..], true),
        (&["--color=never"], false),
        (&["--json"], false),
        (&["--color=always", "--json"], false),
        (&["--color=always", "--format=json"], false),
    ] {
        for tail in [
            [selector, &["--bad"]].concat(),
            [&["--bad"][..], selector].concat(),
        ] {
            let args = [&["gis", "read"][..], &tail].concat();
            let (status, out, err) = capture(Some(GIS), &args);
            assert_eq!(status, ExitCode::from(2));
            assert!(out.is_empty());
            assert!(err.contains("--bad"));
            assert_eq!(err.contains('\x1b'), colored, "{args:?} {err:?}");
        }
    }
}

#[test]
fn unmatched_values_after_a_typo_do_not_hide_output_options() {
    for command in [
        &["gis", "list"][..],
        &["gis", "more", "list"],
        &["gis", "read", "path"],
        &["gis", "more", "read", "path"],
    ] {
        for (selector, colored) in [
            (&["--color=never"][..], false),
            (&["--json"], false),
            (&["--color", "always"], true),
        ] {
            let args = [command, &["--limt", "10"], selector].concat();
            let (status, out, err) = capture(Some(GIS), &args);
            assert_eq!(status, ExitCode::from(2));
            assert!(out.is_empty());
            assert!(err.contains("--limt"), "{err:?}");
            assert_eq!(err.contains('\x1b'), colored, "{args:?} {err:?}");
        }
    }
}

#[test]
fn option_like_data_after_unknown_flags_does_not_change_color() {
    for tail in [
        &["read", "--bad", "--", "--json"][..],
        &["last", "stray", "--", "--json"],
        &["pass", "--bad", "--value", "--color=never"],
        &["pass", "--bad", "10", "--value", "--color=never"],
        &["list", "--limt", "10", "--", "--json"],
        &["list", "-x", "10", "--", "--json"],
        &["list", "10", "-ql", "5", "--", "--json"],
        &["pass", "-x", "10", "--value", "--json"],
        &["pass", "10", "--value", "--color=never"],
        &["-x", "plugin", "--json"],
        &["--bad", "plugin", "--json"],
    ] {
        let args = [&["gis", "--color=always"][..], tail].concat();
        let (status, out, err) = capture(Some(GIS), &args);
        assert_eq!(status, ExitCode::from(2));
        assert!(out.is_empty());
        assert!(
            err.starts_with(&GIS.style(Role::Error, "error:", truecolor())),
            "{err:?}"
        );
    }
}

#[test]
fn later_options_do_not_replace_the_original_parse_error() {
    for (unexpected, diagnostic) in [
        ("--bad", "--bad"),
        ("-x", "-x"),
        ("-qx", "-x"),
        ("10", "10"),
    ] {
        let args = ["gis", "more", unexpected, "read", "--color=invalid"];
        let (status, out, err) = capture(Some(GIS), &args);
        assert_eq!(status, ExitCode::from(2));
        assert!(out.is_empty());
        assert!(err.contains(diagnostic), "{args:?} {err:?}");
    }
}

#[test]
fn a_last_positional_only_owns_values_after_the_separator() {
    let args = ["gis", "last", "stray", "--color=always"];
    let (status, out, err) = capture(Some(GIS), &args);
    assert_eq!(status, ExitCode::from(2));
    assert!(out.is_empty());
    assert!(err.contains("stray"), "{err:?}");
    assert!(err.starts_with(&GIS.style(Role::Error, "error:", truecolor())));
}
