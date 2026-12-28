use crate::{Fault, process::Session};
use serde_json::{Value, json};
use std::{path::Path, process::Command, time::Duration};

/// Independent public tool descriptors, one safe invocation and its full v1 result.
pub struct Mcp<'a> {
    pub tools: Value,
    pub read: &'a str,
    pub arguments: Value,
    pub expected: Value,
}

fn request(
    session: &mut Session,
    modern: bool,
    id: u32,
    method: &'static str,
    mut params: Value,
) -> Result<Value, Fault> {
    if modern {
        params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}});
    }
    let frame = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
    session.send(format!("{frame}\n").as_bytes())?;
    let reply: Value =
        serde_json::from_slice(&session.line()?).map_err(|_| Fault::Protocol("framing"))?;
    if reply["jsonrpc"] != "2.0"
        || reply["id"] != id
        || reply.get("result").is_some() == reply.get("error").is_some()
    {
        return Err(Fault::Protocol("reply"));
    }
    if modern
        && reply.get("result").is_some()
        && (reply["result"]["resultType"] != "complete"
            || !reply["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"].is_string())
    {
        return Err(Fault::Protocol(method));
    }
    Ok(reply)
}

impl Mcp<'_> {
    pub fn check(&self, binary: &Path, args: &[&str]) -> Result<(), Fault> {
        let tools = self.tools.as_array().ok_or(Fault::Input)?;
        if !tools
            .iter()
            .any(|t| t["name"] == self.read && t["annotations"]["readOnlyHint"] == true)
            || tools
                .iter()
                .any(|t| t["name"] == "unregistered" || !t["inputSchema"].is_object())
        {
            return Err(Fault::Input);
        }
        for version in ["2025-06-18", "2025-11-25", "2026-07-28"] {
            let dir = tempfile::tempdir()?;
            let mut cmd = Command::new(binary.canonicalize().map_err(|_| Fault::Spawn)?);
            cmd.env_clear()
                .env("HOME", dir.path())
                .env("TMPDIR", dir.path())
                .current_dir(dir.path())
                .args(args);
            let mut session = Session::spawn(&mut cmd, Duration::from_secs(10))?;
            let modern = version == "2026-07-28";
            let (method, params) = if modern {
                ("server/discover", json!({}))
            } else {
                (
                    "initialize",
                    json!({"protocolVersion":version,"capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}),
                )
            };
            let hello = &request(&mut session, modern, 1, method, params)?["result"];
            if !hello["capabilities"]["tools"].is_object()
                || (modern && hello["supportedVersions"] != json!([version]))
                || (!modern
                    && (hello["protocolVersion"] != version
                        || !hello["serverInfo"]["name"].is_string()))
            {
                return Err(Fault::Protocol(method));
            }
            if !modern {
                session
                    .send(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")?;
            }
            let listed = request(&mut session, modern, 2, "tools/list", json!({}))?;
            if listed["result"]["tools"] != self.tools
                || listed["result"].get("nextCursor").is_some()
            {
                return Err(Fault::Protocol("tools/list"));
            }
            let call = request(
                &mut session,
                modern,
                3,
                "tools/call",
                json!({"name":self.read,"arguments":self.arguments}),
            )?;
            let result = &call["result"];
            let text = match result["content"].as_array().map(Vec::as_slice) {
                Some([item]) if item["type"] == "text" => item["text"]
                    .as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok()),
                _ => None,
            };
            if result["isError"] != false
                || result["_meta"]["exitCode"] != 0
                || result.get("structuredContent") != Some(&self.expected)
                || text.as_ref() != Some(&self.expected)
            {
                return Err(Fault::Protocol("tools/call"));
            }
            let rejected = request(
                &mut session,
                modern,
                4,
                "tools/call",
                json!({"name":"unregistered","arguments":{}}),
            )?;
            let error = &rejected["error"];
            if error["code"] != -32602 || !error["message"].is_string() {
                return Err(Fault::Protocol("unknown tool"));
            }
            let end = session.finish()?;
            if end.status != 0 || !end.stdout.is_empty() {
                return Err(Fault::Protocol("shutdown"));
            }
        }
        Ok(())
    }
}
