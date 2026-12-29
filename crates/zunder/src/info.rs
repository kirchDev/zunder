use crate::{BuildIdentity, Outcome};
use clap::{Arg, ArgMatches, Command};
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::{io::Write, process::ExitCode};
use zunder_config::{Config, Loader, Source};
use zunder_diagnostic::Diagnostic;
use zunder_output::{Json, Output};
use zunder_term::{CheckedWriter, Stream, sanitize};

#[cfg(feature = "update")]
use crate::update::{Installation, Kind, Ownership, Product};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    version: String,
    checked_at: u64,
    comparison: &'static str,
}

#[cfg(feature = "update")]
struct Local<'a> {
    product: &'a Product,
    cache: &'a Path,
    installation: Option<(&'a Installation, Ownership)>,
}

#[cfg(feature = "update")]
impl Local<'_> {
    fn install(&self) -> &'static str {
        match self
            .installation
            .and_then(|(install, owner)| self.product.detect(install, owner).ok())
        {
            Some(Kind::Managed) => "managed",
            Some(Kind::Standalone) => "standalone",
            Some(Kind::Receiptless) => "receiptless",
            Some(Kind::Conflict) => "conflict",
            Some(Kind::Interrupted) => "interrupted",
            Some(Kind::Unknown) | None => "unknown",
        }
    }

    fn last_check(&self, build: &BuildIdentity) -> Option<Check> {
        let record = self.product.last_check(self.cache).ok()?;
        let (checked_at, version) = record.last_valid?;
        if checked_at > record.attempt? {
            return None;
        }
        let comparison = match version.cmp(build.version()) {
            std::cmp::Ordering::Greater => "newer",
            std::cmp::Ordering::Equal => "same",
            std::cmp::Ordering::Less => "older",
        };
        Some(Check {
            version: version.to_string(),
            checked_at,
            comparison,
        })
    }
}

type Inspect<'a> = Box<dyn FnOnce() -> Extension + 'a>;

#[derive(Serialize)]
#[serde(untagged)]
enum Extension {
    Empty {},
    Fields {
        available: bool,
        data: Map<String, Value>,
    },
    Unavailable {
        available: bool,
        error: ExtensionError,
    },
}

#[derive(Serialize)]
struct ExtensionError {
    code: &'static str,
    message: &'static str,
    suggestion: &'static str,
}

type Load<'a> = Box<dyn FnOnce(Option<&Path>) -> Result<Provenance, Diagnostic> + 'a>;

#[derive(Default, Serialize)]
struct Provenance {
    keys: Vec<Key>,
    omitted: bool,
}

#[derive(Serialize)]
struct Key {
    key: String,
    source: &'static str,
    trust: &'static str,
}

/// Local inputs for one offline invocation.
pub struct Info<'a> {
    build: &'a BuildIdentity,
    #[cfg(feature = "update")]
    local: Option<Local<'a>>,
    load: Option<Load<'a>>,
    extend: Option<Inspect<'a>>,
}

#[derive(Serialize)]
struct Report<'a> {
    tool: &'a str,
    version: String,
    build: String,
    install: &'static str,
    #[serde(rename = "lastCheck")]
    last_check: Option<Check>,
    config: Provenance,
    extension: Extension,
}

impl Report<'_> {
    fn human(&self) -> String {
        let mut text = format!("{} {}\nBuild: {}\n", self.tool, self.version, self.build);
        text.push_str(&format!("Install: {}\n", self.install));
        if let Some(check) = &self.last_check {
            text.push_str(&format!(
                "Last check: {} at {} ({})\n",
                check.version, check.checked_at, check.comparison
            ));
        } else {
            text.push_str("Last check: unavailable\n");
        }
        for key in &self.config.keys {
            text.push_str(&format!("{}: {} ({})\n", key.key, key.source, key.trust));
        }
        if self.config.omitted {
            text.push_str("Some configuration keys omitted.\n");
        }
        match &self.extension {
            Extension::Empty {} => {}
            Extension::Fields { data, .. } => {
                text.push_str("Extension:\n");
                for (name, value) in data {
                    let value = sanitize(&value.to_string());
                    text.push_str(&format!("  {}: {value}\n", sanitize(name)));
                }
            }
            Extension::Unavailable { error, .. } => {
                text.push_str(&format!(
                    "{}: {} {}\n",
                    error.code, error.message, error.suggestion
                ));
            }
        }
        text
    }
}

impl<'a> Info<'a> {
    pub fn new(build: &'a BuildIdentity) -> Self {
        Self {
            build,
            load: None,
            extend: None,
            #[cfg(feature = "update")]
            local: None,
        }
    }

    /// Read only this product's cache and optional installation evidence.
    /// No client, transport or update permission is needed.
    #[cfg(feature = "update")]
    pub fn updates(
        mut self,
        product: &'a Product,
        cache: &'a Path,
        installation: Option<(&'a Installation, Ownership)>,
    ) -> Self {
        self.local = Some(Local {
            product,
            cache,
            installation,
        });
        self
    }

    /// Inspect local tool data once. Only return public fields. The error
    /// itself is discarded because it may contain private details.
    pub fn extension<E>(
        mut self,
        inspect: impl FnOnce() -> Result<Map<String, Value>, E> + 'a,
    ) -> Self {
        self.extend = Some(Box::new(move || match inspect() {
            Ok(data) => Extension::Fields {
                available: true,
                data,
            },
            Err(_) => Extension::Unavailable {
                available: false,
                error: ExtensionError {
                    code: "info.extension_unavailable",
                    message: "Optional tool information is unavailable.",
                    suggestion: "Check the tool's local data.",
                },
            },
        }));
        self
    }

    /// Declare only public static paths, in schema order. Stop at dynamic maps.
    /// Map tool trust to a public label, never to the source file or value.
    pub fn config<C: Config + 'a>(
        mut self,
        loader: Loader<C>,
        keys: &'static [&'static [&'static str]],
        trust: impl Fn(&C::Trust) -> &'static str + 'a,
    ) -> Self {
        self.load = Some(Box::new(move |flag| {
            let (loaded, omitted) = loader.load_for_report(flag, keys).map_err(|mut error| {
                error.location = None;
                error
            })?;
            let mut config = Provenance {
                omitted,
                ..Provenance::default()
            };
            for key in keys {
                let origin = loaded
                    .origin(key)
                    .filter(|_| !key.is_empty())
                    .ok_or_else(|| {
                        Diagnostic::new(
                            "info.config",
                            "Missing configuration provenance",
                            "Check the public configuration schema.",
                        )
                    })?;
                let source = match origin.source {
                    Source::Flag => "flag",
                    Source::Environment => "environment",
                    Source::Ancestor => "ancestor",
                    Source::Xdg => "xdg",
                    Source::AboveRoot => "aboveRoot",
                    Source::Default => "default",
                };
                config.keys.push(Key {
                    key: key.join("."),
                    source,
                    trust: trust(&origin.trust),
                });
            }
            Ok(config)
        }));
        self
    }

    pub(crate) fn command(&self) -> Command {
        let command = Command::new("info").about("Show local tool information");
        if self.load.is_some() {
            command.arg(
                Arg::new("config")
                    .long("config")
                    .value_name("FILE")
                    .value_parser(clap::value_parser!(PathBuf)),
            )
        } else {
            command
        }
    }

    fn collect<'c>(
        self,
        command: &'c Command,
        matches: &ArgMatches,
    ) -> Result<Report<'c>, Diagnostic> {
        let config = match self.load {
            Some(load) => load(
                matches
                    .subcommand_matches("info")
                    .unwrap()
                    .get_one::<PathBuf>("config")
                    .map(PathBuf::as_path),
            )?,
            None => Provenance::default(),
        };
        let (install, last_check) = ("unknown", None);
        #[cfg(feature = "update")]
        let (install, last_check) = self
            .local
            .map(|local| (local.install(), local.last_check(self.build)))
            .unwrap_or((install, last_check));
        let extension = self.extend.map_or(Extension::Empty {}, |inspect| inspect());
        Ok(Report {
            extension,
            install,
            last_check,
            tool: command.get_name(),
            config,
            version: self.build.version().to_string(),
            build: self.build.to_string(),
        })
    }

    pub(crate) fn run(
        self,
        command: &Command,
        matches: &ArgMatches,
        stdout: impl Write,
        stderr: impl Write,
    ) -> ExitCode {
        let output = Output::Formatted {
            default: "human",
            extra: &[],
            json: Json::New,
        };
        let status = output.run(
            matches,
            "info",
            &mut CheckedWriter::new(Stream::Stdout, stdout),
            || {
                let result = self.collect(command, matches);
                zunder_output::Outcome {
                    status: if result.is_ok() { 0 } else { 2 },
                    result,
                }
            },
            |_, outcome| {
                outcome
                    .result
                    .as_ref()
                    .map(|report| report.human().into_bytes())
                    .map_err(Clone::clone)
            },
        );
        match status {
            Ok(code) => ExitCode::from(code),
            Err(mut error) => {
                if error.code == "output.write" {
                    error.message = "Cannot write tool information".into();
                }
                Outcome::Error(format!("{error}\n")).render(std::io::sink(), stderr)
            }
        }
    }
}
