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

mod document;
mod process;
mod result;
mod scheduler;
mod tool;
use scheduler::{Call, Scheduler};
pub use tool::{Effect, Kind, Param, Tool};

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

fn send(out: &mut impl Write, reply: Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(&reply)?;
    bytes.push(b'\n');
    out.write_all(&bytes)?;
    out.flush()
}

impl Server<'_> {
    /// Read until EOF and join all children. Cancellation suppresses replies
    /// but cannot undo a started change or stop an active remote read.
    pub fn serve(&self, input: impl BufRead, out: impl Write + Send) -> io::Result<()> {
        // Even a truncated result needs room for status, notice and metadata.
        if self.info().to_string().len() + 256 > result::BUDGET {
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

    fn info(&self) -> Value {
        json!({"name":self.name,"title":self.name,"version":self.version})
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
        if msg["jsonrpc"] != "2.0" {
            return Some(error(id, -32600, "Expected JSON-RPC 2.0"));
        }
        let Some(method) = msg["method"].as_str() else {
            if msg.get("result").or(msg.get("error")).is_some() {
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
        if method == "initialize" {
            let Some(version) = params["protocolVersion"].as_str() else {
                return invalid("Expected protocolVersion");
            };
            *initialized = true;
            let version = if version == "2025-06-18" {
                version
            } else {
                "2025-11-25"
            };
            let initialized = json!({
                "protocolVersion":version,
                "capabilities":{"tools":{}},
                "serverInfo":self.info()
            });
            return Some(self.result(id, initialized, false));
        }

        let meta = &params["_meta"];
        let version = meta.get("io.modelcontextprotocol/protocolVersion");
        if method == "ping" && version.is_none() {
            return Some(self.result(id, json!({}), false));
        }
        let modern = version.is_some() || !*initialized || method == "server/discover";
        const MODERN: &str = "2026-07-28";
        if modern {
            let Some(version) = version.and_then(Value::as_str) else {
                return invalid("Expected protocol version in _meta");
            };
            if version != MODERN {
                let mut reply = error(Some(id), -32022, "Unsupported protocol version");
                reply["error"]["data"] = json!({
                    "supported":[MODERN],
                    "requested":version.chars().take(1000).collect::<String>()
                });
                return Some(reply);
            }
            if !meta["io.modelcontextprotocol/clientCapabilities"].is_object() {
                return invalid("Expected client capabilities in _meta");
            }
        }
        let mut body = match method {
            "server/discover" => json!({"supportedVersions":[MODERN],"capabilities":{"tools":{}}}),
            "tools/list" => {
                json!({"tools":self.tools.iter().map(Tool::describe).collect::<Vec<_>>()})
            }
            "tools/call" => {
                let Some(tool) = self.tools.iter().find(|t| params["name"] == t.name) else {
                    return invalid("Unknown tool");
                };
                let Some(values) = params.get("arguments").unwrap_or(&empty).as_object() else {
                    return invalid("Expected an object for arguments");
                };
                return match tool.arguments(values) {
                    Err(reason) => Some(self.result(id, failure(reason), modern)),
                    Ok(args) => scheduler.submit(
                        self,
                        Call {
                            id: id.clone(),
                            modern,
                            args,
                            effect: tool.effect,
                        },
                    ),
                };
            }
            _ => return Some(error(Some(id), -32601, "Method not found")),
        };
        if modern {
            body["ttlMs"] = json!(3_600_000);
            body["cacheScope"] = json!("public");
        }
        Some(self.result(id, body, modern))
    }
}
