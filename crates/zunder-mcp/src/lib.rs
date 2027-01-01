//! Synchronous MCP over newline-delimited JSON-RPC.
//!
//! Register explicit command paths in the executable that implements them.
//! Each child must write one v1 document to stdout, including on failure.
//! Child stderr stays private. Redact sensitive values before placing them
//! in a document, since both representations carry its entire contents.
//!
//! ```no_run
//! use zunder_mcp::{Effect, Kind, Param, Server, Tool};
//!
//! let inspect = Tool {
//!     name: "inspect",
//!     description: "Inspect one file",
//!     command: &["inspect"],
//!     params: &[Param { name: "path", kind: Kind::Positional, required: true }],
//!     effect: Effect::Local,
//! };
//! let server = Server { name: "sample", version: "1", tools: &[inspect] };
//! server.serve(std::io::stdin().lock(), std::io::stdout())?;
//! # Ok::<(), std::io::Error>(())
//! ```
#![forbid(unsafe_code)]

use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

const MAX_LINE: u64 = 1 << 20;

/// One fixed tool registry. Start a fresh session for each connection.
pub struct Server<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub tools: &'a [Tool],
}

const MODERN: &str = "2026-07-28";
const LATEST_LEGACY_VERSION: &str = "2025-11-25";
const JUNE_VERSION: &str = "2025-06-18";
const SUPPORTED_VERSIONS: &[&str] = &[MODERN, LATEST_LEGACY_VERSION, JUNE_VERSION];

mod document;
pub mod metadata;
mod process;
mod result;
mod scheduler;
mod tool;
use scheduler::{Call, Scheduler};
pub use tool::{Effect, JsonTool, Kind, Param, Tool};

fn failure(text: &str) -> Value {
    json!({"isError":true,"content":[{"type":"text","text":text}]})
}

fn error(id: Option<&Value>, code: i32, text: &str) -> Value {
    let mut reply = json!({"jsonrpc":"2.0","error":{"code":code,"message":text}});
    if let Some(id) = id {
        reply["id"] = id.clone();
    }
    reply
}

/// Transport settings and additional tools for one connection.
pub struct Session<'a> {
    server: &'a Server<'a>,
    json_tools: Vec<JsonTool>,
    strict: bool,
    private: bool,
    compact: bool,
    instructions: Option<&'a str>,
}

impl Server<'_> {
    /// Configure an individual connection without changing the registered tools.
    pub fn session(&self) -> Session<'_> {
        Session {
            server: self,
            json_tools: Vec::new(),
            strict: false,
            private: false,
            compact: false,
            instructions: None,
        }
    }

    /// Read until EOF and join all children. Cancellation suppresses replies
    /// but cannot undo a started change or stop an active remote read.
    pub fn serve(&self, input: impl BufRead, out: impl Write + Send) -> io::Result<()> {
        self.session().serve(input, out)
    }
}

impl<'a> Session<'a> {
    /// Require client information at initialization and validate modern request
    /// metadata. Advertise the two supported legacy versions during discovery.
    pub fn strict(mut self) -> Self {
        self.strict = true;
        self
    }

    /// Keep discovery and tool listings private and disable caching.
    pub fn private_catalog(mut self) -> Self {
        self.private = true;
        self
    }

    /// Omit the optional title and exit-code extension from replies.
    pub fn compact_metadata(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Include consumer guidance in discovery and initialization.
    pub fn instructions(mut self, text: &'a str) -> Self {
        self.instructions = Some(text);
        self
    }

    /// Add a tool whose child validates a single, structured input object.
    pub fn json_tool(mut self, tool: JsonTool) -> Self {
        self.json_tools.push(tool);
        self
    }

    /// Validate the complete registry before starting any children.
    pub fn serve(&self, input: impl BufRead, out: impl Write + Send) -> io::Result<()> {
        let mut names: std::collections::HashSet<_> =
            self.server.tools.iter().map(|t| t.name).collect();
        for tool in &self.json_tools {
            if !tool.valid() || !names.insert(tool.name()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid or duplicate JSON tool",
                ));
            }
        }
        // Even a truncated result needs room for status, notice and metadata.
        if self.info().to_string().len()
            + self
                .instructions
                .map_or(0, |text| json!(text).to_string().len())
            + 256
            > result::BUDGET
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Server metadata exceeds result budget",
            ));
        }
        Scheduler::run(self, input, out)
    }

    fn read(
        &self,
        mut input: impl BufRead,
        scheduler: &Scheduler<impl Write + Send>,
    ) -> io::Result<()> {
        let mut line = Vec::new();
        let mut initialized = false;
        loop {
            line.clear();
            input.by_ref().take(MAX_LINE).read_until(b'\n', &mut line)?;
            if !line.ends_with(b"\n") {
                if line.len() as u64 == MAX_LINE && input.skip_until(b'\n')? > 0 {
                    scheduler.reply(error(None, -32600, "Message too long"))?;
                    continue;
                }
                return Ok(());
            }
            if line.trim_ascii().is_empty() {
                continue;
            }
            if let Some(reply) = self.receive(&line, &mut initialized, scheduler) {
                scheduler.reply(reply)?;
            }
        }
    }

    fn versions(&self) -> &'static [&'static str] {
        if self.strict {
            SUPPORTED_VERSIONS
        } else {
            &[MODERN]
        }
    }

    fn info(&self) -> Value {
        let mut info = json!({"name":self.server.name,"version":self.server.version});
        if !self.compact {
            info["title"] = json!(self.server.name);
        }
        info
    }

    fn decorate(&self, body: &mut Value, modern: bool) {
        if modern {
            body["resultType"] = json!("complete");
            body["_meta"]["io.modelcontextprotocol/serverInfo"] = self.info();
        }
    }

    fn result(&self, id: &Value, mut body: Value, modern: bool) -> Value {
        if body.get("resultType").is_none() {
            self.decorate(&mut body, modern);
        }
        json!({"jsonrpc":"2.0","id":id,"result":body})
    }

    fn receive(
        &self,
        line: &[u8],
        initialized: &mut bool,
        scheduler: &Scheduler<impl Write + Send>,
    ) -> Option<Value> {
        let Some(msg) = document::parse(line) else {
            return Some(error(None, -32700, "Parse error"));
        };
        let id = msg
            .get("id")
            .filter(|v| v.is_string() || v.is_i64() || v.is_u64());
        let response = msg.get("result").or(msg.get("error")).is_some();
        if self.strict {
            if response && msg.get("method").is_none() {
                return None;
            }
            if msg.get("id").is_some() && id.is_none() {
                return Some(error(None, -32600, "Invalid request id"));
            }
            if response || msg["jsonrpc"] != "2.0" || !msg["method"].is_string() {
                return Some(error(id, -32600, "Invalid Request"));
            }
        }
        if msg["jsonrpc"] != "2.0" {
            return Some(error(id, -32600, "Expected JSON-RPC 2.0"));
        }
        let Some(method) = msg["method"].as_str() else {
            if response {
                return None;
            }
            return Some(error(id, -32600, "Missing method"));
        };
        if msg.get("id").is_none() {
            if method == "notifications/cancelled"
                && let Some(id) = msg["params"].get("requestId")
            {
                scheduler.cancel(id);
            }
            return None;
        }
        let Some(id) = id else {
            return Some(error(None, -32600, "Expected a string or integer ID"));
        };
        let invalid = |text| Some(error(Some(id), -32602, text));
        let empty = json!({});
        let params = msg.get("params").unwrap_or(&empty);
        if !params.is_object() {
            return invalid("Expected an object for params");
        }
        let version = if self.strict {
            match metadata::request_version(method, params, *initialized) {
                Ok(version) => version,
                Err(reason) => return invalid(reason),
            }
        } else {
            let meta = &params["_meta"];
            let supplied = meta.get("io.modelcontextprotocol/protocolVersion");
            if method == "initialize"
                || (method != "server/discover"
                    && supplied.is_none()
                    && (*initialized || method == "ping"))
            {
                None
            } else {
                let Some(version) = supplied.and_then(Value::as_str) else {
                    return invalid("Expected protocol version in _meta");
                };
                if version == MODERN
                    && !meta["io.modelcontextprotocol/clientCapabilities"].is_object()
                {
                    return invalid("Expected client capabilities in _meta");
                }
                Some(version)
            }
        };
        let modern = version.is_some();
        if let Some(version) = version
            && version != MODERN
        {
            if self.strict && SUPPORTED_VERSIONS.contains(&version) {
                return invalid("Use initialize for legacy protocol versions");
            }
            let mut reply = error(Some(id), -32022, "Unsupported protocol version");
            reply["error"]["data"] = json!({
                "supported": self.versions(),
                "requested":version.chars().take(1000).collect::<String>()
            });
            return Some(reply);
        }
        if !modern && method == "initialize" {
            if self.strict && *initialized {
                return Some(error(Some(id), -32600, "Session already initialized"));
            }
            let Some(version) = params["protocolVersion"].as_str() else {
                return invalid("Expected protocolVersion");
            };
            let version = if version == JUNE_VERSION {
                version
            } else {
                LATEST_LEGACY_VERSION
            };
            if self.strict
                && (!params["capabilities"].is_object()
                    || !metadata::valid_client_info(&params["clientInfo"], version))
            {
                return invalid("Expected capabilities and clientInfo");
            }
            *initialized = true;
            let mut body = json!({
                "protocolVersion":version,
                "capabilities":{"tools":{}},
                "serverInfo":self.info()
            });
            if let Some(text) = self.instructions {
                body["instructions"] = json!(text);
            }
            return Some(self.result(id, body, false));
        }
        if !modern && method == "ping" {
            return Some(self.result(id, json!({}), false));
        }
        let mut body = match method {
            "server/discover" => {
                let mut body =
                    json!({"supportedVersions":self.versions(),"capabilities":{"tools":{}}});
                if let Some(text) = self.instructions {
                    body["instructions"] = json!(text);
                }
                body
            }
            "tools/list" => {
                if self.strict && modern && params.get("cursor").is_some() {
                    return invalid("Invalid cursor");
                }
                let tools = self
                    .server
                    .tools
                    .iter()
                    .map(Tool::describe)
                    .chain(self.json_tools.iter().map(|tool| tool.definition.clone()));
                json!({"tools":tools.collect::<Vec<_>>()})
            }
            "tools/call" => {
                if self.strict && modern && !metadata::valid_retry_params(params) {
                    return invalid("Invalid requestState or inputResponses");
                }
                if self.strict && !params["name"].is_string() {
                    return invalid("Expected a tool name");
                }
                let Some(values) = params.get("arguments").unwrap_or(&empty).as_object() else {
                    return invalid("Expected an object for arguments");
                };
                let (args, effect) = if let Some(tool) =
                    self.server.tools.iter().find(|t| params["name"] == t.name)
                {
                    (tool.arguments(values), tool.effect)
                } else if let Some(tool) =
                    self.json_tools.iter().find(|t| params["name"] == t.name())
                {
                    (tool.arguments(values), tool.effect)
                } else {
                    return invalid(if self.strict {
                        "Unknown tool name"
                    } else {
                        "Unknown tool"
                    });
                };
                return match args {
                    Err(reason) => Some(self.result(id, failure(reason), modern)),
                    Ok(args) => scheduler.submit(
                        self,
                        Call {
                            id: id.clone(),
                            modern,
                            args,
                            effect,
                        },
                    ),
                };
            }
            _ => return Some(error(Some(id), -32601, "Method not found")),
        };
        if modern {
            body["ttlMs"] = json!(if self.private { 0 } else { 3_600_000 });
            body["cacheScope"] = json!(if self.private { "private" } else { "public" });
        }
        Some(self.result(id, body, modern))
    }
}
