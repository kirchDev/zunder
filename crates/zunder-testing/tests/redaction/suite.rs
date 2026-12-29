use crate::{process::Session, scan};
use serde_json::{Value, json};
use std::{env, fs, os::unix::fs::PermissionsExt, process::Command, time::Duration};

fn document(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap_or_else(|_| panic!("invalid JSON capture"))
}

// Deserialize the envelope directly so duplicate IDs cannot overwrite each other.
#[derive(serde::Deserialize)]
struct Reply {
    jsonrpc: String,
    id: u64,
    result: Value,
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
}

fn reply(frame: &[u8], shutdown: &[u8]) -> Option<Value> {
    let line = frame.strip_suffix(b"\n")?;
    if !shutdown.is_empty() || line.contains(&b'\n') {
        return None;
    }
    let reply: Reply = serde_json::from_slice(line).ok()?;
    if reply.jsonrpc != "2.0" || reply.id != 37 || reply.extra.contains_key("error") {
        return None;
    }
    Some(reply.result)
}

fn check_reply(frame: &[u8], shutdown: &[u8], expected: &Value) {
    let result = reply(frame, shutdown).expect("invalid MCP reply");
    assert!(result["isError"] == true && result["_meta"]["exitCode"] == 2);
    assert!(result["resultType"] == "complete");
    assert!(&result["structuredContent"] == expected);
    let [item] = result["content"].as_array().unwrap().as_slice() else {
        panic!("missing MCP text");
    };
    assert!(item["type"] == "text");
    assert!(&document(item["text"].as_str().unwrap().as_bytes()) == expected);
}

fn reply_controls() {
    let valid = b"{\"jsonrpc\":\"2.0\",\"id\":37,\"result\":{},\"extra\":true}\n";
    assert!(reply(valid, b"").is_some());
    assert!(reply(b"{\n", &valid[1..]).is_none());
    assert!(reply(valid, b"\n").is_none());
    assert!(reply(valid, valid).is_none());
    assert!(reply(valid.trim_ascii_end(), b"").is_none());
    for id in ["36", "37", "null", r#""37""#] {
        let duplicate = [format!("{{\"id\":{id},").as_bytes(), &valid[1..]].concat();
        assert!(reply(&duplicate, b"").is_none());
    }
    for id in ["36", "null", r#""37""#, "37.0"] {
        let wrong = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{}}}}\n");
        assert!(reply(wrong.as_bytes(), b"").is_none());
    }
}

pub fn run(case: &'static str) {
    verify(case, None).unwrap();
    if case == "mcp" {
        reply_controls();
        for channel in ["child.stderr", "child.stdout", "hook.stdout", "hook.stderr"] {
            assert_eq!(verify(case, Some(channel)), Err((case, channel, "token")));
        }
    }
}

type Leak = (&'static str, &'static str, &'static str);

fn verify(case: &'static str, inject: Option<&str>) -> Result<(), Leak> {
    let root = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let dir = root.path();
    if let Some(channel) = inject {
        fs::write(dir.join("inject"), channel).unwrap();
    }
    let home = dir.join("home");
    fs::create_dir(&home).unwrap();
    let nonce = dir.file_name().unwrap().to_str().unwrap();
    let markers = scan::markers(nonce);
    let [token, indexed, quoted] = &markers;
    let mut cmd = Command::new(env::current_exe().unwrap());
    cmd.env_clear()
        .current_dir(dir)
        .env("HOME", &home)
        .env("TMPDIR", dir)
        .env("SAMPLE_NONCE", nonce)
        .env("GH_TOKEN", token)
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "http.extraHeader")
        .env(
            "GIT_CONFIG_VALUE_0",
            format!("Authorization: Bearer {indexed}"),
        )
        .env(
            "GIT_CONFIG_PARAMETERS",
            format!("'http.extraHeader'='Authorization: Bearer {quoted}'"),
        )
        .args(match case {
            "human" => &["inspect", "-vv"][..],
            "json" => &["inspect", "-vv", "--json"],
            "mcp" => &["mcp"],
            _ => unreachable!(),
        });
    let mut session = Session::spawn(&mut cmd, Duration::from_secs(10)).unwrap();
    let frame = if case == "mcp" {
        let request = json!({"jsonrpc":"2.0","id":37,"method":"tools/call","params":{
            "name":"inspect","arguments":{},"_meta":{
                "io.modelcontextprotocol/protocolVersion":"2026-07-28",
                "io.modelcontextprotocol/clientCapabilities":{}
            }
        }});
        session.send(format!("{request}\n").as_bytes()).unwrap();
        session.line().unwrap()
    } else {
        Vec::new()
    };
    let output = session.finish().unwrap();
    let scan = |channel, bytes: &[u8]| -> Result<(), Leak> {
        scan::check(case, channel, bytes, &markers)?;
        for (marker, label) in markers.iter().zip(scan::LABELS) {
            let mut corrupted = bytes.to_vec();
            // Leaks after invalid UTF-8 must still be detected.
            corrupted.push(0xff);
            corrupted.extend(marker.as_bytes());
            assert_eq!(
                scan::check(case, channel, &corrupted, &markers),
                Err((case, channel, label))
            );
        }
        Ok(())
    };
    if case == "mcp" {
        scan("transcript", &frame)?;
        scan("shutdown", &output.stdout)?;
    } else {
        scan("stdout", &output.stdout)?;
    }
    scan("stderr", &output.stderr)?;
    let read = |channel| -> Result<Vec<u8>, Leak> {
        let bytes =
            fs::read(dir.join(channel)).unwrap_or_else(|_| panic!("{case} {channel} missing"));
        scan(channel, &bytes)?;
        Ok(bytes)
    };
    let child_out = read("child.stdout")?;
    let child_err = read("child.stderr")?;
    let command = read("command.event")?;
    let url = read("url.event")?;
    let hook_out = read("hook.stdout")?;
    let hook_err = read("hook.stderr")?;
    assert!(read("inputs.present")? == b"yes");

    let event = json!({"schemaVersion":1,"tool":"sample","event":"finish","fields":{
        "code":"sample.denied","token":"[redacted]","indexed":"[redacted]","quoted":"[redacted]"
    }});
    assert!(document(&command) == event && document(&url) == event);
    assert!(hook_out == command && hook_err == b"delivery rejected\n");

    let mut logs = concat!(
        "debug: inspect [redacted] [redacted] [redacted]\n",
        "warn: URL hook failed\n",
        "warn: command hook failed\n"
    )
    .to_owned();
    let failure = json!({"command":"inspect","schemaVersion":1,"ok":false,"error":{
        "code":"sample.denied","message":"Inspection failed","suggestion":"Check access"
    }});
    if case == "human" {
        logs.push_str("error[sample.denied]: Inspection failed\nhelp: Check access\n");
        assert!(child_out.is_empty());
    } else {
        assert!(document(&child_out) == failure);
    }
    assert!(child_err == logs.as_bytes());
    if case == "mcp" {
        assert!(output.status == 0 && output.stderr.is_empty());
        check_reply(&frame, &output.stdout, &failure);
    } else {
        assert!(output.status == 2 && output.stdout == child_out && output.stderr == child_err);
    }
    Ok(())
}
