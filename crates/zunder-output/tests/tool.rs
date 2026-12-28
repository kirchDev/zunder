use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use serde_json::{Value, json};
use std::ffi::{OsStr, OsString};
use zunder_diagnostic::{Diagnostic, Location};
use zunder_output::{Json, Outcome, Output, with_output};
use zunder_term::{CheckedWriter, Stream};

#[derive(Parser)]
struct Tool {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    Version,
    Next,
    Check,
    Fail {
        #[arg(long)]
        located: bool,
    },
}

#[derive(Default, Debug)]
struct Capture {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    status: u8,
    calls: usize,
}

fn invoke(args: &[&str]) -> Capture {
    let mut capture = Capture::default();
    let mut stderr = CheckedWriter::new(Stream::Stderr, &mut capture.stderr);
    let matches = with_output(Tool::command())
        .try_get_matches_from(std::iter::once("tool").chain(args.iter().copied()))
        .unwrap();
    let tool = Tool::from_arg_matches(&matches).unwrap();
    let output = Output::Formatted {
        default: "human",
        extra: match tool.command {
            Action::Check => &["csv"],
            _ => &[],
        },
        json: match tool.command {
            Action::Check => Json::New,
            _ => Json::V1,
        },
    };
    capture.status = output
        .run(
            &matches,
            "bumpthis",
            &mut CheckedWriter::new(Stream::Stdout, &mut capture.stdout),
            || {
                capture.calls += 1;
                if !matches!(tool.command, Action::Next) {
                    stderr.write_all(b"working\n").unwrap();
                }
                match tool.command {
                    Action::Next => Outcome {
                        status: 0,
                        result: Ok(json!({"version":"1.3.0", "bump":"minor"})),
                    },
                    Action::Version => Outcome {
                        status: 0,
                        result: Ok(json!({"version": "0.12.0"})),
                    },
                    Action::Check => Outcome {
                        status: 1,
                        result: Ok(json!({"drift": true})),
                    },
                    Action::Fail { located } => {
                        let mut error = Diagnostic::new(
                            "cli.invalid_arguments",
                            "unexpected argument found: --invalid",
                            "Run `bumpthis --help` to see the supported arguments.",
                        );
                        if located {
                            error = error.at(Location::Command("bumpthis".into()));
                        }
                        Outcome {
                            status: 2,
                            result: Err(error),
                        }
                    }
                }
            },
            |format, outcome| {
                if matches!(tool.command, Action::Next) {
                    let data = outcome.result.as_ref().unwrap();
                    Ok(format!(
                        "{} ({})\n",
                        data["version"].as_str().unwrap(),
                        data["bump"].as_str().unwrap()
                    )
                    .into_bytes())
                } else {
                    Ok(format.as_bytes().to_vec())
                }
            },
        )
        .unwrap_or_else(|error| {
            stderr.write_all(error.to_string().as_bytes()).unwrap();
            2
        });
    capture
}

const VERSION: &str = r#"{"command":"bumpthis","data":{"version":"0.12.0"},"ok":true,"schemaVersion":1}
"#;

fn assert_json(args: &[&str], status: u8, expected: &str) {
    let result = invoke(args);
    assert_eq!(result.status, status);
    assert_eq!(result.calls, 1);
    assert_eq!(result.stderr, b"working\n");
    assert_eq!(result.stdout, expected.as_bytes());
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap(),
        serde_json::from_str::<Value>(expected).unwrap()
    );
}

#[test]
fn json_version_matches_the_existing_envelope() {
    assert_json(&["--json", "version"], 0, VERSION);
}

#[test]
fn findings_complete_but_diagnostics_replace_data() {
    assert_json(
        &["--json", "check"],
        1,
        r#"{"command":"bumpthis","data":{"drift":true},"ok":true,"schemaVersion":1}
"#,
    );
    assert_json(
        &["--json", "fail", "--located"],
        2,
        r#"{"command":"bumpthis","error":{"code":"cli.invalid_arguments","location":{"kind":"command","value":"bumpthis"},"message":"unexpected argument found: --invalid","suggestion":"Run `bumpthis --help` to see the supported arguments."},"ok":false,"schemaVersion":1}
"#,
    );
    assert_json(
        &["--json", "fail"],
        2,
        r#"{"command":"bumpthis","error":{"code":"cli.invalid_arguments","message":"unexpected argument found: --invalid","suggestion":"Run `bumpthis --help` to see the supported arguments."},"ok":false,"schemaVersion":1}
"#,
    );
}

fn assert_usage(args: &[&str]) {
    let result = invoke(args);
    assert_eq!(result.status, 2, "{args:?}");
    assert_eq!(result.calls, 0, "{args:?}");
    assert!(result.stdout.is_empty());
    assert!(result.stderr.starts_with(b"error[cli.invalid_arguments]"));
}

#[test]
fn selectors_agree_across_the_command_boundary_or_stop_before_dispatch() {
    for left in ["--json", "--format=json"] {
        for right in [
            "--json",
            "--format=json",
            "--output-schema=legacy",
            "--output-schema=v1",
        ] {
            assert_json(&[left, "version", right], 0, VERSION);
            assert_json(&[right, "version", left], 0, VERSION);
        }
        for args in [
            [left, "version", "--format=human"],
            ["--format=human", "version", left],
            ["version", left, "--format=human"],
            ["version", "--format=human", left],
            [left, "--format=human", "version"],
            ["--format=human", left, "version"],
        ] {
            assert_usage(&args);
        }
    }
    assert_json(&["version", "--format", "json"], 0, VERSION);
    assert_usage(&["version", "--output-schema", "v2"]);
    assert_usage(&["--output-schema=v2", "version", "--json"]);
    assert_usage(&["--output-schema=v1", "version", "--output-schema=legacy"]);
    assert_usage(&["version", "--format=csv"]);
    for pin in ["legacy", "v1"] {
        let human = invoke(&["version", "--output-schema", pin]);
        assert_eq!(
            (human.calls, human.status, human.stdout),
            (1, 0, b"human".to_vec())
        );
    }
}

#[test]
fn legacy_requires_history_only_for_json_and_formats_are_command_specific() {
    assert_usage(&["--json", "check", "--output-schema", "legacy"]);
    assert_usage(&["--output-schema=legacy", "check", "--format=json"]);
    for pin in ["legacy", "v1"] {
        let custom = invoke(&["check", "--format", "csv", "--output-schema", pin]);
        assert_eq!(
            (custom.calls, custom.status, custom.stdout),
            (1, 1, b"csv".to_vec())
        );
    }
    assert_usage(&["--format=csv", "version"]);
}

// gitignore-sync 0.13.0 audit --format json with a single "foobar" line.
const AUDIT: &[u8] = include_bytes!("audit.txt");

#[test]
fn explicit_pins_survive_a_default_switch_without_state_between_calls() {
    use zunder_output::Schema;
    for default in [Schema::Legacy, Schema::V1] {
        let output = Output::Formatted {
            default: "json",
            extra: &[],
            json: Json::Legacy { default },
        };
        let audit: Value = serde_json::from_slice(AUDIT).unwrap();
        for (args, legacy) in [
            (vec!["audit", "--output-schema=v1"], false),
            (vec!["--output-schema=legacy", "audit"], true),
            (vec!["audit"], default == Schema::Legacy),
            (vec!["audit", "--json"], default == Schema::Legacy),
            (vec!["--format=json", "audit", "--output-schema=v1"], false),
            (vec!["--json", "audit", "--output-schema=legacy"], true),
        ] {
            let matches =
                with_output(clap::Command::new("tool").subcommand(clap::Command::new("audit")))
                    .try_get_matches_from(std::iter::once("tool").chain(args))
                    .unwrap();
            let mut stdout = Vec::new();
            let status = output
                .run(
                    &matches,
                    "audit",
                    &mut CheckedWriter::new(Stream::Stdout, &mut stdout),
                    || Outcome {
                        status: 0,
                        result: Ok(&audit),
                    },
                    |format, _| {
                        assert_eq!(format, "json");
                        Ok(AUDIT.to_vec())
                    },
                )
                .unwrap();
            assert_eq!(status, 0);
            if legacy {
                assert_eq!(stdout, AUDIT);
            } else {
                assert_eq!(
                    serde_json::from_slice::<Value>(&stdout).unwrap(),
                    json!({"command":"audit","data":audit,"ok":true,"schemaVersion":1})
                );
            }
        }
    }
}

#[test]
fn human_default_matches_the_pre_switch_fixture() {
    let cases: Value =
        serde_json::from_str(include_str!("../../../fixtures/expected/cases.json")).unwrap();
    let next = &cases["bumpthis next"];
    for args in [
        vec!["next"],
        vec!["next", "--output-schema=v1"],
        vec!["--output-schema=legacy", "next"],
    ] {
        let captured = invoke(&args);
        assert_eq!(captured.calls, 1);
        assert_eq!(captured.status as u64, next["status"]);
        assert_eq!(captured.stdout, next["stdout"].as_str().unwrap().as_bytes());
        assert_eq!(captured.stderr, next["stderr"].as_str().unwrap().as_bytes());
    }
}

#[test]
fn raw_streams_keep_exact_bytes() {
    for bytes in [
        b"/a directory/file\xff\n".as_slice(),
        b"export X='a b'\ncd \"$X\"\n".as_slice(),
        b"/path without newline".as_slice(),
    ] {
        for args in [
            vec![],
            vec!["--output-schema=v1"],
            vec!["--output-schema=legacy"],
            vec!["--json"],
            vec!["--output-schema=no"],
        ] {
            let matches = with_output(clap::Command::new("tool"))
                .try_get_matches_from(std::iter::once("tool").chain(args.clone()))
                .unwrap();
            let mut stdout = Vec::new();
            let mut calls = 0;
            let result = Output::Raw.run(
                &matches,
                "path",
                &mut CheckedWriter::new(Stream::Stdout, &mut stdout),
                || {
                    calls += 1;
                    Outcome {
                        status: 0,
                        result: Ok(json!({})),
                    }
                },
                |_, _| Ok(bytes.to_vec()),
            );
            if args == ["--output-schema=no"] {
                assert_eq!(result.unwrap_err().code, "cli.invalid_arguments");
                assert_eq!(calls, 0);
                assert!(stdout.is_empty());
            } else {
                assert_eq!(result.unwrap(), 0);
                assert_eq!(calls, 1);
                assert_eq!(stdout, bytes);
            }
        }
    }
}

#[test]
fn nested_commands_keep_all_selections_and_positional_arguments() {
    let command = clap::Command::new("tool").subcommand(
        clap::Command::new("repo")
            .subcommand(clap::Command::new("show").arg(clap::Arg::new("name"))),
    );
    let matches = with_output(command)
        .try_get_matches_from([
            "tool",
            "--format=json",
            "repo",
            "--json",
            "show",
            "--",
            "--output-schema=no",
        ])
        .unwrap();
    let mut bytes = vec![];
    let result = Output::Formatted {
        default: "human",
        extra: &[],
        json: Json::New,
    }
    .run(
        &matches,
        "show",
        &mut CheckedWriter::new(Stream::Stdout, &mut bytes),
        || {
            let show = matches
                .subcommand_matches("repo")
                .unwrap()
                .subcommand_matches("show")
                .unwrap();
            Outcome {
                status: 0,
                result: Ok(json!({"name": show.get_one::<String>("name")})),
            }
        },
        |_, _| unreachable!(),
    );
    assert_eq!(result.unwrap(), 0);
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap()["data"]["name"],
        "--output-schema=no"
    );
}

#[test]
fn missing_output_options_cannot_dispatch_or_panic() {
    let matches = Tool::command()
        .try_get_matches_from(["tool", "version"])
        .unwrap();
    let result = Output::Raw.run::<Value>(
        &matches,
        "version",
        &mut CheckedWriter::new(Stream::Stdout, Vec::new()),
        || unreachable!(),
        |_, _| unreachable!(),
    );
    assert!(result.is_err());
}

#[derive(Parser)]
enum Forwarder {
    #[command(subcommand)]
    Repo(RepoAction),
    #[command(external_subcommand)]
    External(Vec<OsString>),
}

#[derive(Subcommand)]
enum RepoAction {
    #[command(external_subcommand)]
    External(Vec<OsString>),
}

fn forward(prefix: &[&str], tail: &[&OsStr], output: Output) -> Capture {
    let argv = std::iter::once("tool")
        .chain(prefix.iter().copied())
        .map(OsStr::new)
        .chain(tail.iter().copied());
    let matches = with_output(Forwarder::command())
        .try_get_matches_from(argv)
        .unwrap();
    let args = match Forwarder::from_arg_matches(&matches).unwrap() {
        Forwarder::External(args) | Forwarder::Repo(RepoAction::External(args)) => args,
    };
    let mut capture = Capture::default();
    capture.status = output
        .run(
            &matches,
            "plugin",
            &mut CheckedWriter::new(Stream::Stdout, &mut capture.stdout),
            || {
                capture.calls += 1;
                assert_eq!(args, tail);
                Outcome {
                    status: 0,
                    result: Ok(json!({})),
                }
            },
            |format, _| match format {
                "raw" => Ok(args.last().unwrap().as_encoded_bytes().to_vec()),
                _ => Ok(format.as_bytes().to_vec()),
            },
        )
        .unwrap_or_else(|error| {
            assert_eq!(error.code, "cli.invalid_arguments");
            2
        });
    capture
}

#[test]
fn external_commands_use_enclosing_output_options() {
    let formatted = || Output::Formatted {
        default: "human",
        extra: &[],
        json: Json::New,
    };
    let plugin = &["plugin".as_ref()];
    let default = forward(&[], plugin, formatted());
    assert_eq!((default.calls, default.status), (1, 0));
    assert_eq!(default.stdout, b"human");
    let raw = forward(&[], plugin, Output::Raw);
    assert_eq!((raw.calls, raw.status), (1, 0));
    assert_eq!(raw.stdout, b"plugin");

    for (prefix, name) in [
        (&["--json"][..], "plugin"),
        (&["--format=json", "repo"], "plugin"),
        (&["repo", "--json"], "plugin"),
        (&["--json", "repo", "--format=json"], "plugin"),
        (&["--json", "--"], "repo"),
    ] {
        let tail = [name, "--format=human", "--output-schema=bad"].map(OsStr::new);
        let result = forward(prefix, &tail, formatted());
        assert_eq!((result.calls, result.status), (1, 0));
        assert_eq!(
            result.stdout,
            b"{\"command\":\"plugin\",\"data\":{},\"ok\":true,\"schemaVersion\":1}\n"
        );
    }

    for options in [
        &["--json", "repo", "--format=human"][..],
        &["--output-schema=bad", "repo"],
        &["--json", "--output-schema=legacy"],
    ] {
        let result = forward(options, plugin, formatted());
        assert_eq!((result.calls, result.status), (0, 2));
        assert!(result.stdout.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn raw_external_commands_receive_non_utf8_arguments() {
    use std::os::unix::ffi::OsStrExt;
    let path = OsStr::from_bytes(b"file\xff");
    let result = forward(&["--json", "repo"], &["plugin".as_ref(), path], Output::Raw);
    assert_eq!((result.calls, result.status), (1, 0));
    assert_eq!(result.stdout, b"file\xff");
}
