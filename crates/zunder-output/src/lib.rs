//! Command output selection and delivery for clap-based tools.
//!
//! Call [`with_output`] once on the final command tree. Pass its matches and
//! the selected command's output contract to [`Output::run`]. Keep logging on
//! stderr and report a returned diagnostic there with status 2.
//!
//! ```
//! use serde_json::json;
//! use zunder_output::{Json, Outcome, Output, with_output};
//! use zunder_term::{CheckedWriter, Stream};
//!
//! let matches = with_output(clap::Command::new("count"))
//!     .try_get_matches_from(["count", "--json"])?;
//! let output = Output::Formatted { default: "human", extra: &[], json: Json::New };
//! let mut bytes = vec![];
//! let status = output.run(
//!     &matches,
//!     "count",
//!     &mut CheckedWriter::new(Stream::Stdout, &mut bytes),
//!     || Outcome { status: 0, result: Ok(json!({"count": 3})) },
//!     |_, _| Ok(b"3 items\n".to_vec()),
//! )?;
//! assert_eq!(status, 0);
//! assert_eq!(serde_json::from_slice::<serde_json::Value>(&bytes)?["data"]["count"], 3);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#![forbid(unsafe_code)]

use clap::{Arg, ArgAction, ArgMatches, Command};
use serde::Serialize;
use serde_json::json;
use std::io::Write;
pub use zunder_diagnostic::Diagnostic;
use zunder_diagnostic::Location;
use zunder_term::CheckedWriter;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schema {
    V1,
    Legacy,
}

/// JSON history belongs to a command, independently of its default format.
pub enum Json {
    /// No earlier JSON contract.
    New,
    /// Legacy and v1 are the same envelope.
    V1,
    /// Keep a distinct tool-supplied JSON representation available.
    Legacy { default: Schema },
}

pub enum Output<'a> {
    /// A path or shell-code stream, always emitted verbatim.
    Raw,
    Formatted {
        default: &'a str,
        extra: &'a [&'a str],
        json: Json,
    },
}

/// Supply the data object itself, including for commands that already use v1.
/// A finding is a completed result with a nonzero status.
pub struct Outcome<T> {
    pub status: u8,
    pub result: Result<T, Diagnostic>,
}

/// Add the output options to the tool's clap tree before its single parse.
/// Use local occurrences because clap propagates only one level's global values.
pub fn with_output(command: Command) -> Command {
    command
        .arg(
            Arg::new("zunder.format")
                .long("format")
                .help("Choose the command output format")
                .value_name("FORMAT")
                .action(ArgAction::Append),
        )
        .arg(
            Arg::new("zunder.json")
                .long("json")
                .help("Alias for --format json")
                .action(ArgAction::Count),
        )
        .arg(
            Arg::new("zunder.schema")
                .long("output-schema")
                .help("Select the JSON schema without changing the format")
                .value_name("v1|legacy")
                .action(ArgAction::Append),
        )
        .mut_subcommands(with_output)
}

fn usage(message: &str) -> Diagnostic {
    Diagnostic::new(
        "cli.invalid_arguments",
        message,
        "Check the output options in --help.",
    )
}

fn select<'a>(slot: &mut Option<&'a str>, value: &'a str) -> Result<(), Diagnostic> {
    if slot.is_some_and(|previous| previous != value) {
        return Err(usage("Conflicting output selections"));
    }
    *slot = Some(value);
    Ok(())
}

enum Selection<'a> {
    V1,
    Tool(&'a str),
}

impl Output<'_> {
    fn resolve<'a>(
        &'a self,
        matches: &'a ArgMatches,
        symbolic: impl Fn(&str, &str) -> bool,
    ) -> Result<Selection<'a>, Diagnostic> {
        let mut format = None;
        let mut schema = None;
        let mut level = matches;
        loop {
            let missing = || {
                Diagnostic::new(
                    "output.options",
                    "Missing output options",
                    "Call with_output before parsing.",
                )
            };
            let aliases = level
                .try_get_one::<u8>("zunder.json")
                .ok()
                .flatten()
                .ok_or_else(missing)?;
            if *aliases > 0 {
                select(&mut format, "json")?;
            }
            for value in level
                .try_get_many::<String>("zunder.format")
                .map_err(|_| missing())?
                .into_iter()
                .flatten()
            {
                if !symbolic("zunder.format", value) {
                    select(&mut format, value)?;
                }
            }
            for value in level
                .try_get_many::<String>("zunder.schema")
                .map_err(|_| missing())?
                .into_iter()
                .flatten()
            {
                if symbolic("zunder.schema", value) {
                    continue;
                }
                if !matches!(value.as_str(), "v1" | "legacy") {
                    return Err(usage("Expected --output-schema v1 or legacy"));
                }
                select(&mut schema, value)?;
            }
            let Some((_, child)) = level.subcommand() else {
                break;
            };
            // Clap stores external arguments under "" even when the tail is empty.
            if child.contains_id("") {
                break;
            }
            level = child;
        }
        let Self::Formatted {
            default,
            extra,
            json,
        } = self
        else {
            if !matches!(format, None | Some("human" | "json")) {
                return Err(usage("Unsupported command format"));
            }
            return Ok(Selection::Tool("raw"));
        };
        let format = format.unwrap_or(default);
        if !matches!(format, "json" | "human") && !extra.contains(&format) {
            return Err(usage("Unsupported command format"));
        }
        let envelope = format == "json"
            && match (json, schema) {
                (Json::New, Some("legacy")) => {
                    return Err(usage("This command has no legacy JSON output"));
                }
                (Json::Legacy { .. }, Some("legacy")) => false,
                (Json::Legacy { default }, None) => *default == Schema::V1,
                _ => true,
            };
        Ok(if envelope {
            Selection::V1
        } else {
            Selection::Tool(format)
        })
    }

    /// Validate the selection for handlers that return an already rendered payload.
    pub fn format<'a>(&'a self, matches: &'a ArgMatches) -> Result<&'a str, Diagnostic> {
        self.example_format(matches, |_, _| false)
    }

    // Only the static checker can supply validated symbolic output options.
    #[doc(hidden)]
    pub fn example_format<'a>(
        &'a self,
        matches: &'a ArgMatches,
        symbolic: impl Fn(&str, &str) -> bool,
    ) -> Result<&'a str, Diagnostic> {
        self.selection(matches, symbolic).map(|(format, _)| format)
    }

    /// Resolve format and JSON schema together, ignoring symbolic example values.
    pub fn selection<'a>(
        &'a self,
        matches: &'a ArgMatches,
        symbolic: impl Fn(&str, &str) -> bool,
    ) -> Result<(&'a str, Option<Schema>), Diagnostic> {
        match self.resolve(matches, symbolic)? {
            Selection::V1 => Ok(("json", Some(Schema::V1))),
            Selection::Tool("json") => Ok(("json", Some(Schema::Legacy))),
            Selection::Tool(format) => Ok((format, None)),
        }
    }

    /// Validate before dispatch and deliver exactly one command outcome.
    /// `render` receives "raw", "human", a custom format or "json" for distinct legacy JSON.
    /// Route returned diagnostics to stderr, even after a partial stdout write.
    pub fn run<T: Serialize>(
        &self,
        matches: &ArgMatches,
        command: &str,
        stdout: &mut CheckedWriter<impl Write>,
        execute: impl FnOnce() -> Outcome<T>,
        render: impl FnOnce(&str, &Outcome<T>) -> Result<Vec<u8>, Diagnostic>,
    ) -> Result<u8, Diagnostic> {
        let selection = self.resolve(matches, |_, _| false)?;
        let outcome = execute();
        let bytes = match selection {
            Selection::V1 => envelope(command, outcome.result)?,
            Selection::Tool(format) => render(format, &outcome)?,
        };
        stdout
            .write_all(&bytes)
            .and_then(|_| stdout.flush())
            .map_err(|err| {
                Diagnostic::new(
                    "output.write",
                    err.to_string(),
                    "Check the output destination.",
                )
            })?;
        Ok(outcome.status)
    }
}

fn encoding(err: serde_json::Error) -> Diagnostic {
    Diagnostic::new(
        "output.encode",
        err.to_string(),
        "Check the command's result.",
    )
}

fn diagnostic(error: Diagnostic) -> serde_json::Value {
    let mut object = json!({"code": error.code});
    if let Some(location) = error.location {
        let (kind, value) = match location {
            Location::File(value) => ("file", value),
            Location::Tag(value) => ("tag", value),
            Location::Commit(value) => ("commit", value),
            Location::Command(value) => ("command", value),
            Location::Repository(value) => ("repository", value),
        };
        object["location"] = json!({"kind": kind, "value": value});
    }
    object["message"] = error.message.into();
    object["suggestion"] = error.suggestion.into();
    object
}

/// Encode a completed result or diagnostic for a handler returning rendered output.
pub fn envelope<T: Serialize>(
    command: &str,
    result: Result<T, Diagnostic>,
) -> Result<Vec<u8>, Diagnostic> {
    let doc = match result {
        Ok(data) => {
            let data = serde_json::to_value(data).map_err(encoding)?;
            if !data.is_object() {
                return Err(Diagnostic::new(
                    "output.encode",
                    "Expected an object for v1 data",
                    "Check the command's result.",
                ));
            }
            json!({"command": command, "data": data, "ok": true, "schemaVersion": 1})
        }
        Err(error) => {
            json!({"command": command, "error": diagnostic(error), "ok": false, "schemaVersion": 1})
        }
    };
    let mut bytes = serde_json::to_vec(&doc).map_err(encoding)?;
    bytes.push(b'\n');
    Ok(bytes)
}
