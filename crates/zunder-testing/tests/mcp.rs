#[cfg(not(unix))]
fn main() {}

#[cfg(unix)]
fn main() {
    use serde_json::json;
    use std::{env, io};
    use zunder_mcp::{Effect, Kind, Param, Server, Tool};
    use zunder_testing::{Fault, Mcp};
    let envelope = json!({"command":"inspect","data":{"value":"read"},"ok":true,"schemaVersion":1});
    let tool = Tool {
        name: "inspect",
        description: "Inspect",
        effect: Effect::Local,
        command: &["inspect"],
        params: &[Param {
            name: "value",
            kind: Kind::Positional,
            required: true,
        }],
    };
    match env::args().nth(1).as_deref() {
        Some("inspect") => {
            assert_eq!(
                env::args().skip(2).collect::<Vec<_>>(),
                [
                    "--format",
                    "json",
                    "--output-schema",
                    "v1",
                    "--no-input",
                    "--",
                    "read"
                ]
            );
            println!("{envelope}");
        }
        Some(mode @ ("mcp" | "extra" | "trailing")) => {
            let mut tools = vec![tool];
            if mode == "extra" {
                tools.push(Tool {
                    name: "private",
                    ..tools[0]
                });
            }
            Server {
                name: "demo",
                version: "1",
                tools: &tools,
            }
            .serve(io::stdin().lock(), io::stdout())
            .unwrap();
            if mode == "trailing" {
                println!("unexpected");
            }
        }
        Some("wrong-id") => println!(r#"{{"jsonrpc":"2.0","id":9,"result":{{}}}}"#),
        Some("silent") => {
            let mut line = String::new();
            io::stdin().read_line(&mut line).unwrap();
        }
        _ => {
            let mut suite = Mcp {
                tools: json!([{"name":"inspect","description":"Inspect",
                "inputSchema":{"type":"object","properties":{"value":{"type":"string","minLength":1}},"required":["value"],"additionalProperties":false},
                "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}}]),
                read: "inspect",
                arguments: json!({"value":"read"}),
                expected: envelope,
            };
            let bin = env::current_exe().unwrap();
            suite.check(&bin, &["mcp"]).unwrap();
            assert_eq!(
                suite.check(&bin, &["trailing"]),
                Err(Fault::Protocol("shutdown"))
            );
            for mode in ["extra", "silent", "wrong-id"] {
                assert!(suite.check(&bin, &[mode]).is_err());
            }
            suite.tools[0]["inputSchema"]["required"] = json!([]);
            assert_eq!(
                suite.check(&bin, &["mcp"]),
                Err(Fault::Protocol("tools/list"))
            );
        }
    }
}
