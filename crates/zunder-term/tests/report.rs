use std::ffi::OsStr;
use zunder_term::{Level, ReportOptions, Reporter};

#[test]
fn levels_are_resolved_once_per_invocation() {
    for (quiet, verbose, log, expected) in [
        (false, 0, None, "error: e\nwarn: w\n"),
        (false, 0, Some(""), "error: e\nwarn: w\n"),
        (false, 0, Some("warn"), "error: e\nwarn: w\n"),
        (false, 0, Some("error"), "error: e\n"),
        (false, 0, Some("info"), "error: e\nwarn: w\ninfo: i\n"),
        (
            false,
            0,
            Some("debug"),
            "error: e\nwarn: w\ninfo: i\ndebug: d\n",
        ),
        (true, 0, Some("debug"), "error: e\n"),
        (false, 1, Some("error"), "error: e\nwarn: w\ninfo: i\n"),
        (
            false,
            2,
            Some("invalid"),
            "error: e\nwarn: w\ninfo: i\ndebug: d\n",
        ),
        (false, 3, None, "error: e\nwarn: w\ninfo: i\ndebug: d\n"),
        (
            false,
            0,
            Some("secret\x1b"),
            "warn: invalid log level, using warn\nerror: e\nwarn: w\n",
        ),
    ] {
        let options = ReportOptions {
            quiet,
            verbose,
            log: log.map(OsStr::new),
            ..Default::default()
        };
        let mut bytes = vec![];
        let mut reporter = Reporter::new(&mut bytes, options).unwrap();
        for (level, message) in [
            (Level::Error, "e"),
            (Level::Warn, "w"),
            (Level::Info, "i"),
            (Level::Debug, "d"),
        ] {
            reporter.log(level, message).unwrap();
        }
        assert_eq!(bytes, expected.as_bytes());
    }
    let mut bytes = vec![];
    assert!(
        Reporter::new(
            &mut bytes,
            ReportOptions {
                quiet: true,
                verbose: 1,
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(bytes.is_empty());
}

#[test]
fn foreign_messages_are_redacted_before_escaping_even_on_failure() {
    let secrets = [
        OsStr::new("token\nabc"),
        OsStr::new("abcdef"),
        OsStr::new(""),
    ];
    let mut bytes = vec![];
    let mut reporter = Reporter::new(
        &mut bytes,
        ReportOptions {
            verbose: 2,
            sensitive: &secrets,
            ..Default::default()
        },
    )
    .unwrap();
    reporter
        .log(Level::Debug, "seen token\nabcdef\r\x1b")
        .unwrap();
    reporter.log(Level::Error, "failed: abcdef abcdef").unwrap();
    assert_eq!(
        bytes,
        b"debug: seen [redacted]\\r\\u{1b}\nerror: failed: [redacted] [redacted]\n"
    );
}

#[test]
fn progress_uses_only_stderr_eligibility_and_leaves_git_lines_intact() {
    use zunder_term::{ColorChoice, ColorEnv};
    for (tty, ci, quiet, color, shown) in [
        (true, false, false, ColorChoice::Auto, true),
        (true, false, false, ColorChoice::Never, true),
        (true, false, false, ColorChoice::Always, true),
        (false, false, false, ColorChoice::Always, false),
        (true, true, false, ColorChoice::Always, false),
        (true, false, true, ColorChoice::Always, false),
    ] {
        use std::io::{Read, Write};
        let (mut reader, mut git) = std::io::pipe().unwrap();
        let mut reporter = Reporter::new(
            git.try_clone().unwrap(),
            ReportOptions {
                stderr_terminal: tty,
                ci,
                quiet,
                color,
                color_env: ColorEnv {
                    no_color: Some(OsStr::new("0")),
                    ..Default::default()
                },
                sensitive: &[OsStr::new("secret")],
                log: Some(OsStr::new("error")),
                ..Default::default()
            },
        )
        .unwrap();
        reporter.progress("fetch secret\r").unwrap();
        git.write_all(b"git: done\n").unwrap();
        reporter.progress("finish").unwrap();
        reporter.log(Level::Error, "failed").unwrap();
        drop(reporter);
        drop(git);
        let mut bytes = vec![];
        reader.read_to_end(&mut bytes).unwrap();
        let expected = if shown {
            "fetch [redacted]\\r\ngit: done\nfinish\n"
        } else {
            "git: done\n"
        };
        let error = if color == ColorChoice::Always {
            "\x1b[1merror\x1b[0m: failed\n"
        } else {
            "error: failed\n"
        };
        assert_eq!(bytes, format!("{expected}{error}").as_bytes());
    }
}
