use serde_json::{Value, json};
use std::io;
use zunder_mcp::Server;

fn transcript(input: &[u8]) -> Vec<Value> {
    let mut output = Vec::new();
    Server {
        name: "sample",
        version: "1",
        tools: &[],
    }
    .serve(input, &mut output)
    .unwrap();
    assert!(output.is_empty() || output.ends_with(b"\n"));
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn only_complete_frames_reach_dispatch() {
    let ping = r#"{"jsonrpc":"2.0","id":"7","method":"ping"}"#;
    let line = ping.to_owned() + &" ".repeat((1 << 20) - 1 - ping.len());
    let replies = transcript(format!("{line}\n{line} {ping}\n{{\n{ping}\n{ping}").as_bytes());
    assert_eq!(replies.len(), 4);
    assert_eq!(replies[0], json!({"jsonrpc":"2.0","id":"7","result":{}}));
    assert_eq!(replies[1]["error"]["code"], -32600);
    assert_eq!(replies[2]["error"]["code"], -32700);
    assert_eq!(replies[3], replies[0]);
}

#[test]
fn discovery_is_per_request_and_legacy_initialize_can_repeat() {
    let meta = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}});
    let mut input = String::new();
    let mut request = |method: &str, params: Value| {
        input.push_str(&format!(
            "{}\n",
            json!({"jsonrpc":"2.0","id":7,"method":method,"params":params})
        ))
    };
    request("server/discover", json!({"_meta":meta}));
    request("tools/list", json!({"_meta":meta}));
    request("tools/list", json!({}));
    request(
        "tools/list",
        json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"old"}}),
    );
    request(
        "tools/list",
        json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}),
    );
    request("initialize", json!({}));
    request("initialize", json!({"protocolVersion":42}));
    for version in ["2025-06-18", "2025-11-25", "unknown"] {
        request("initialize", json!({"protocolVersion":version}));
        request("tools/list", json!({}));
    }
    request("tools/call", json!({"name":"private"}));
    request("unknown", json!({}));
    request("ping", json!([]));
    input.push_str(
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","method":"tools/call","params":{"name":"private"}}
{"jsonrpc":"2.0","method":"ping","id":1.5}
"#,
    );
    let r = transcript(input.as_bytes());
    assert_eq!(r.len(), 17);
    assert_eq!(r[0]["result"]["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(r[1]["result"]["tools"], json!([]));
    for reply in &r[..2] {
        assert_eq!(reply["id"], 7);
        let result = &reply["result"];
        assert_eq!(result["resultType"], "complete");
        assert_eq!(
            result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
            "sample"
        );
        assert_eq!(result["ttlMs"], 3600000);
        assert_eq!(result["cacheScope"], "public");
    }
    for i in [2, 4, 5, 6, 13, 15] {
        assert_eq!(r[i]["error"]["code"], -32602);
    }
    assert_eq!(r[3]["error"]["code"], -32022);
    assert_eq!(r[3]["error"]["data"]["supported"], json!(["2026-07-28"]));
    for (i, v) in [(7, "2025-06-18"), (9, "2025-11-25"), (11, "2025-11-25")] {
        assert_eq!(r[i]["result"]["protocolVersion"], v);
        assert_eq!(r[i + 1]["result"], json!({"tools":[]}));
    }
    assert_eq!(r[14]["error"]["code"], -32601);
    assert_eq!(r[16]["error"]["code"], -32600);
}

#[test]
fn broken_output_stops_the_connection_after_the_first_failed_frame() {
    use std::io::{self, Write};
    #[derive(Default)]
    struct Sink {
        writes: usize,
    }
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.writes += 1;
            if self.writes == 1 {
                Ok(bytes.len().min(2))
            } else {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut sink = Sink::default();
    let input = b"{\n{\n";
    let err = Server {
        name: "sample",
        version: "1",
        tools: &[],
    }
    .serve(&input[..], &mut sink)
    .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(sink.writes, 2);
}

#[test]
fn server_metadata_must_leave_room_for_a_bounded_call_result() {
    let name = "a".repeat(48 * 1024);
    let server = Server {
        name: &name,
        version: "1",
        tools: &[],
    };
    assert_eq!(
        server.serve(io::empty(), io::sink()).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

mod frame_conformance {
    use super::*;

    fn ping(id: Value, at_limit: bool) -> Vec<u8> {
        let mut line = json!({"jsonrpc":"2.0","id":id,"method":"ping"})
            .to_string()
            .into_bytes();
        if at_limit {
            line.resize((1 << 20) - 1, b' ');
        }
        line.push(b'\n');
        line
    }

    macro_rules! cases {
        ($name:ident, $id:literal, $at_limit:literal) => {
            mod $name {
                use super::*;

                #[test]
                fn complete() {
                    let actual = transcript(&ping(json!($id), $at_limit));
                    let expected = [json!({"jsonrpc":"2.0","id":$id,"result":{}})];
                    assert_eq!(actual, expected, "left = actual, right = expected");
                }

                #[test]
                fn eof_before_lf() {
                    let mut line = ping(json!($id), $at_limit);
                    line.pop();
                    assert_eq!(transcript(&line), Vec::<Value>::new(), "expected no reply");
                }

                #[test]
                fn after_rejected_line() {
                    let mut input = b"{\n".to_vec();
                    input.extend(ping(json!($id), $at_limit));
                    let actual = transcript(&input);
                    assert_eq!(actual.len(), 2, "expected rejection then ping, got {actual:?}");
                    assert_eq!(actual[0]["error"]["code"], -32700, "expected parse error");
                    let expected = json!({"jsonrpc":"2.0","id":$id,"result":{}});
                    assert_eq!(actual[1], expected, "left = actual, right = expected");
                }
            }
        };
    }

    cases!(integer, 1, false);
    cases!(string, "1", false);
    cases!(integer_at_limit, 3, true);
    cases!(string_at_limit, "3", true);
}

#[test]
fn rejects_ambiguous_or_misleading_json_registrations_before_reading_input() {
    use zunder_mcp::{Effect, JsonTool};
    let server = Server {
        name: "sample",
        version: "1",
        tools: &[],
    };
    let tool = |name: &str, read: bool| JsonTool {
        command: &["inspect"],
        effect: Effect::Local,
        definition: json!({"name":name,"inputSchema":{"type":"object"},"annotations":{"readOnlyHint":read}}),
    };
    for bad in [
        tool("ok", true),
        tool("", true),
        tool("other", false),
        tool("--flag other", true),
    ] {
        let session = server.session().json_tool(tool("ok", true)).json_tool(bad);
        assert_eq!(
            session.serve(&b""[..], io::sink()).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }
}

#[test]
fn strict_clients_negotiate_once_and_cannot_downgrade_invalid_modern_metadata() {
    let server = Server {
        name: "sample",
        version: "1",
        tools: &[],
    };
    let meta = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}});
    let init = json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"tester","version":"1"}});
    let args = [
        ("initialize", init.clone(), 0),
        ("initialize", init, -32600),
        (
            "tools/list",
            json!({"_meta":{"io.modelcontextprotocol/logLevel":"bogus"}}),
            -32602,
        ),
        (
            "tools/list",
            json!({"_meta":meta,"cursor":"unknown"}),
            -32602,
        ),
        (
            "tools/call",
            json!({"_meta":meta,"name":"inspect","inputResponses":[]}),
            -32602,
        ),
        (
            "tools/list",
            json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2029-01-01","io.modelcontextprotocol/clientCapabilities":{}}}),
            -32022,
        ),
        ("server/discover", json!({"_meta":meta}), 0),
        ("ping", json!({}), 0),
    ];
    let mut input = String::new();
    for (id, (method, params, _)) in args.iter().enumerate() {
        input.push_str(&format!(
            "{}\n",
            json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
        ));
    }
    let mut out = Vec::new();
    server
        .session()
        .strict()
        .instructions("Inspect local data")
        .serve(input.as_bytes(), &mut out)
        .unwrap();
    let replies: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), args.len());
    for (id, (method, _, code)) in args.iter().enumerate() {
        let reply = &replies[id];
        assert_eq!(reply["id"], id);
        if *code == 0 {
            assert!(reply["result"].is_object(), "{reply}");
            if *method != "ping" {
                assert_eq!(reply["result"]["instructions"], "Inspect local data");
            }
        } else {
            assert_eq!(reply["error"]["code"], *code, "{reply}");
        }
    }
}
