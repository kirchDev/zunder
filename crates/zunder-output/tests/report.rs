use clap::{Arg, ArgAction, Command};
use serde_json::{Value, json};
use std::ffi::OsStr;
use zunder_diagnostic::Diagnostic;
use zunder_output::{Json, Outcome, Output, with_output};
use zunder_term::{CheckedWriter, Level, ReportOptions, Reporter, Stream};

#[derive(Default)]
struct Capture {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    dispatched: bool,
    status: u8,
}

#[test]
fn command_flags_apply_across_the_command_boundary_before_dispatch() {
    for flags in [
        &["--quiet", "next", "-v"][..],
        &["-vv", "next", "-q"],
        &["next", "--verbose", "--quiet"],
        &["-q", "-v", "next"],
    ] {
        let run = invoke("bumpthis", flags, "debug");
        assert_eq!(run.status, 2);
        assert!(!run.dispatched);
        assert!(run.stdout.is_empty());
    }
    let run = invoke("bumpthis", &["-v", "next", "--verbose"], "error");
    assert_eq!(run.status, 0);
    assert!(run.dispatched);
    assert_eq!(run.stdout, b"1.3.0 (minor)\n");
    assert_eq!(run.stderr, b"info: next\ndebug: inspecting [redacted]\\r\n");
    let run = invoke("bumpthis", &["-q", "next", "--quiet"], "debug");
    assert!(run.stderr.is_empty());
    assert_eq!(run.stdout, b"1.3.0 (minor)\n");
}

fn fixture(name: &str) -> Value {
    let cases: Value =
        serde_json::from_str(include_str!("../../../fixtures/expected/cases.json")).unwrap();
    cases[name].clone()
}

fn invoke(tool: &'static str, args: &[&str], log: &str) -> Capture {
    let mut run = Capture::default();
    let flags = |command: Command| {
        let verbose = Arg::new("verbose").long("verbose").action(ArgAction::Count);
        command
            .arg(if tool == "gis" {
                verbose
            } else {
                verbose.short('v')
            })
            .arg(
                Arg::new("quiet")
                    .long("quiet")
                    .short('q')
                    .action(ArgAction::Count),
            )
    };
    let command = if tool == "gis" {
        flags(Command::new(tool))
            .arg(
                Arg::new("short_version")
                    .short('v')
                    .action(ArgAction::SetTrue),
            )
            .subcommand(flags(Command::new("sync")))
    } else {
        flags(Command::new(tool))
            .subcommand(flags(Command::new("next")))
            .subcommand(flags(Command::new("fail")))
            .subcommand(flags(Command::new("mcp")))
    };
    let matches = with_output(command)
        .try_get_matches_from(std::iter::once(tool).chain(args.iter().copied()))
        .unwrap();
    let mut stdout = CheckedWriter::new(Stream::Stdout, &mut run.stdout);
    if tool == "gis" && matches.get_flag("short_version") {
        stdout.write_all(b"0.13.0\n").unwrap();
        stdout.flush().unwrap();
        return run;
    }
    let (name, command) = matches.subcommand().unwrap();
    let options = ReportOptions {
        verbose: matches
            .get_count("verbose")
            .saturating_add(command.get_count("verbose")),
        quiet: matches.get_count("quiet") > 0 || command.get_count("quiet") > 0,
        log: Some(OsStr::new(log)),
        mcp: name == "mcp",
        sensitive: &[OsStr::new("synthetic-secret")],
        ..Default::default()
    };
    let Ok(mut reporter) = Reporter::new(&mut run.stderr, options) else {
        run.status = 2;
        return run;
    };
    let output = if name == "mcp" {
        Output::Raw
    } else {
        Output::Formatted {
            default: "human",
            extra: &[],
            json: Json::New,
        }
    };
    run.status = output
        .run(
            &matches,
            tool,
            &mut stdout,
            || {
                run.dispatched = true;
                reporter.log(Level::Info, name).unwrap();
                reporter
                    .log(Level::Debug, "inspecting synthetic-secret\r")
                    .unwrap();
                if name == "fail" {
                    reporter
                        .log(Level::Error, "request synthetic-secret failed")
                        .unwrap();
                    return Outcome {
                        status: 2,
                        result: Err(Diagnostic::new(
                            "sample.failed",
                            "Request failed",
                            "Check the input",
                        )),
                    };
                }
                Outcome {
                    status: 0,
                    result: Ok(json!({"version":"1.3.0","bump":"minor"})),
                }
            },
            |_, _| {
                let payload = match name {
                    "sync" => fixture("gitignore-sync sync")["stdout"].clone(),
                    "mcp" => fixture("bumpthis mcp")["stdout"][0].clone(),
                    _ => fixture("bumpthis next")["stdout"].clone(),
                };
                Ok(payload.as_str().unwrap().as_bytes().to_vec())
            },
        )
        .unwrap();
    run
}

#[test]
fn gis_keeps_short_version_and_accepts_only_long_verbosity() {
    let run = invoke("gis", &["-v"], "debug");
    assert_eq!(run.status, 0);
    assert!(!run.dispatched);
    assert_eq!(run.stdout, b"0.13.0\n");
    assert!(run.stderr.is_empty());
    let run = invoke("gis", &["sync", "--verbose"], "warn");
    assert!(run.dispatched);
    assert_eq!(run.stderr, b"info: sync\n");
    assert_eq!(
        run.stdout,
        fixture("gitignore-sync sync")["stdout"]
            .as_str()
            .unwrap()
            .as_bytes()
    );
}

#[test]
fn verbose_success_and_failure_preserve_machine_bytes() {
    for (args, status, expected) in [
        (&["-vv", "next", "--json"][..], 0, "{\"command\":\"bumpthis\",\"data\":{\"bump\":\"minor\",\"version\":\"1.3.0\"},\"ok\":true,\"schemaVersion\":1}\n".to_owned()),
        (&["--format", "json", "fail", "-vv"], 2, "{\"command\":\"bumpthis\",\"error\":{\"code\":\"sample.failed\",\"message\":\"Request failed\",\"suggestion\":\"Check the input\"},\"ok\":false,\"schemaVersion\":1}\n".to_owned()),
        (&["-vv", "mcp"], 0, fixture("bumpthis mcp")["stdout"][0].as_str().unwrap().to_owned()),
    ] {
        let run = invoke("bumpthis", args, "warn");
        assert_eq!(run.status, status);
        assert!(run.dispatched);
        assert_eq!(run.stdout, expected.as_bytes());
        let stderr = String::from_utf8(run.stderr).unwrap();
        assert!(stderr.contains("debug: inspecting [redacted]\\r\n"));
        assert!(!stderr.contains("synthetic-secret"));
        if status == 2 { assert!(stderr.contains("error: request [redacted] failed\n")); }
    }
}
