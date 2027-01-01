use serde_json::{Map, Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Safe to terminate once the client cancels.
    Local,
    /// May have started work outside this process.
    Remote,
    /// Runs serially with other changes, alongside reads.
    Change {
        destructive: bool,
        idempotent: bool,
        open_world: bool,
    },
}

#[derive(Clone, Copy)]
pub enum Kind {
    /// A nonempty string, joined to the fixed option with `=`.
    Option(&'static str),
    /// A nonnegative integer for the given option.
    Count(&'static str),
    /// Include the flag only for true.
    Flag(&'static str),
    /// A nonempty string after the option terminator. Only trailing
    /// optional positional arguments may be omitted.
    Positional,
}

pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub required: bool,
}

/// Only these fixed command words and explicitly declared options reach the CLI.
/// Bind a positional only to a value, never to an external subcommand.
pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub command: &'static [&'static str],
    pub params: &'static [Param],
    pub effect: Effect,
}

impl Tool {
    fn positional_dependencies(&self) -> impl Iterator<Item = (&Param, &Param)> {
        let positions = self
            .params
            .iter()
            .filter(|p| matches!(p.kind, Kind::Positional));
        positions
            .clone()
            .zip(positions.skip(1))
            .filter(|(previous, _)| !previous.required)
    }

    pub(crate) fn describe(&self) -> Value {
        let mut properties = Map::new();
        let mut required = Vec::new();
        for p in self.params {
            let schema = match p.kind {
                Kind::Flag(_) => json!({"type":"boolean"}),
                Kind::Count(_) => json!({"type":"integer","minimum":0}),
                _ => json!({"type":"string","minLength":1}),
            };
            properties.insert(p.name.to_owned(), schema);
            if p.required {
                required.push(p.name);
            }
        }
        let (read, destructive, idempotent, open_world) = match self.effect {
            Effect::Change {
                destructive,
                idempotent,
                open_world,
            } => (false, destructive, idempotent, open_world),
            other => (true, false, true, other == Effect::Remote),
        };
        let mut tool = json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": {
                "type":"object",
                "properties":properties,
                "required":required,
                "additionalProperties":false
            },
            "annotations":{
                "readOnlyHint":read,
                "destructiveHint":destructive,
                "idempotentHint":idempotent,
                "openWorldHint":open_world
            }
        });
        for (previous, current) in self.positional_dependencies() {
            tool["inputSchema"]["dependentRequired"][current.name] = json!([previous.name]);
        }
        tool
    }

    pub(crate) fn arguments(
        &self,
        values: &Map<String, Value>,
    ) -> Result<Vec<String>, &'static str> {
        if self.command.is_empty()
            || values
                .keys()
                .any(|key| !self.params.iter().any(|p| p.name == key))
        {
            return Err("Unknown argument or command");
        }
        for (previous, current) in self.positional_dependencies() {
            if values.contains_key(current.name) && !values.contains_key(previous.name) {
                return Err("Cannot skip a positional argument");
            }
        }
        let mut args: Vec<_> = self
            .command
            .iter()
            .copied()
            .chain(["--format", "json", "--output-schema", "v1", "--no-input"])
            .map(String::from)
            .collect();
        let mut positional = Vec::new();
        for p in self.params {
            let Some(value) = values.get(p.name) else {
                if p.required {
                    return Err("Missing required argument");
                }
                continue;
            };
            match p.kind {
                Kind::Flag(flag) => {
                    if value.as_bool().ok_or("Expected a boolean")? {
                        args.push(flag.into());
                    }
                }
                Kind::Count(flag) => {
                    let count = value.as_u64().ok_or("Expected a nonnegative integer")?;
                    args.push(format!("{flag}={count}"));
                }
                kind => {
                    let text = value.as_str().ok_or("Expected a string")?;
                    if text.trim().is_empty()
                        || text.len() > 4096
                        || text.chars().any(|c| c.is_control() && c != '\t')
                    {
                        return Err(
                            "Expected nonempty text up to 4096 bytes without control characters",
                        );
                    }
                    if let Kind::Option(flag) = kind {
                        args.push(format!("{flag}={text}"));
                    } else {
                        positional.push(text.to_owned());
                    }
                }
            }
        }
        if !positional.is_empty() {
            args.push("--".into());
            args.extend(positional);
        }
        Ok(args)
    }
}

/// A fixed re-execution route for input that cannot be represented by simple
/// options, for example arrays and multiline proposals. The child must
/// validate the input against the advertised schema before performing work.
/// Both the registered name and the JSON object are single option values.
pub struct JsonTool {
    pub command: &'static [&'static str],
    pub definition: Value,
    pub effect: Effect,
}

impl JsonTool {
    pub(crate) fn name(&self) -> &str {
        self.definition["name"].as_str().unwrap_or_default()
    }

    pub(crate) fn valid(&self) -> bool {
        !self.command.is_empty()
            && self
                .command
                .iter()
                .all(|word| !word.is_empty() && !word.starts_with('-') && !word.contains('\0'))
            && valid_definition(&self.definition, self.effect)
    }

    pub(crate) fn arguments(
        &self,
        values: &Map<String, Value>,
    ) -> Result<Vec<String>, &'static str> {
        let input = serde_json::to_string(values).map_err(|_| "Cannot encode arguments")?;
        let mut args: Vec<_> = self
            .command
            .iter()
            .copied()
            .chain(["--format", "json", "--output-schema", "v1", "--no-input"])
            .map(String::from)
            .collect();
        args.push(format!("--mcp-tool={}", self.name()));
        args.push(format!("--mcp-input={input}"));
        Ok(args)
    }
}

/// A consumer's typed mapping to its existing command grammar. Only static
/// words can become flags or subcommands. Dynamic values are attached to a
/// declared option or placed after the option terminator.
#[derive(Default)]
pub struct Arguments {
    pub words: Vec<&'static str>,
    pub options: Vec<(&'static str, std::ffi::OsString)>,
    pub positional: Vec<String>,
}

impl Arguments {
    pub(crate) fn build(self, command: &[&str]) -> Result<Vec<std::ffi::OsString>, String> {
        use std::ffi::OsString;
        let mut args = Vec::new();
        for word in command.iter().copied().chain(self.words) {
            if reserved(word) {
                return Err("Invalid fixed command word".into());
            }
            args.push(OsString::from(word));
        }
        args.extend(
            ["--format", "json", "--output-schema", "v1", "--no-input"].map(OsString::from),
        );
        for (flag, value) in self.options {
            if !flag.starts_with("--") || flag.contains('=') || reserved(flag) {
                return Err("Invalid option name".into());
            }
            let mut entry = OsString::from(flag);
            entry.push("=");
            entry.push(value);
            args.push(entry);
        }
        if !self.positional.is_empty() {
            args.push("--".into());
            args.extend(self.positional.into_iter().map(OsString::from));
        }
        Ok(args)
    }
}

fn reserved(word: &str) -> bool {
    word.is_empty()
        || word.contains('\0')
        || matches!(
            word.split('=').next(),
            Some("--" | "--format" | "--output-schema" | "--json" | "--no-input")
        )
}

/// A validated v1 document and the separately captured diagnostics. Only
/// opt into consumer presentation for a tool whose stderr is safe to show.
pub struct ChildReport {
    pub code: i32,
    pub document: Value,
    pub stderr: Vec<u8>,
}

type Bind<'a> = dyn Fn(&Map<String, Value>) -> Result<Arguments, String> + Sync + 'a;
type Present<'a> = dyn Fn(ChildReport, bool) -> Value + Sync + 'a;

/// A fixed re-execution route with domain-specific validation and an existing
/// client representation. Neither callback executes a domain command.
pub struct CommandTool<'a> {
    pub command: &'static [&'static str],
    pub definition: Value,
    pub effect: Effect,
    pub bind: Box<Bind<'a>>,
    /// Convert a validated report to a tool result. The boolean selects
    /// per-request metadata versus an initialized legacy session.
    pub present: Box<Present<'a>>,
}

impl CommandTool<'_> {
    pub(crate) fn name(&self) -> &str {
        self.definition["name"].as_str().unwrap_or_default()
    }

    pub(crate) fn valid(&self) -> bool {
        self.command
            .first()
            .is_some_and(|word| !word.starts_with('-'))
            && self.command.iter().all(|word| !reserved(word))
            && valid_definition(&self.definition, self.effect)
    }

    pub(crate) fn arguments(
        &self,
        values: &Map<String, Value>,
    ) -> Result<Vec<std::ffi::OsString>, String> {
        let args = (self.bind)(values)?;
        if values
            .values()
            .filter_map(Value::as_str)
            .any(|s| s.len() > 4096 || s.chars().any(|c| c.is_control() && c != '\t'))
        {
            return Err("Invalid text argument".into());
        }
        args.build(self.command)
    }
}

fn valid_definition(definition: &Value, effect: Effect) -> bool {
    let name = definition["name"].as_str().unwrap_or_default();
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && definition["inputSchema"]["type"] == "object"
        && definition["annotations"]["readOnlyHint"] == !matches!(effect, Effect::Change { .. })
}
