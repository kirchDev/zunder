//! One executable acts as the client, the server and its re-executed CLI.
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, Command, ExitCode, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use zunder::{App, Outcome};
use zunder_mcp::{Effect, JsonTool, Kind, Param, Server, Tool};
use zunder_output::{Json, Output, with_output};
use zunder_term::{CheckedWriter, Reporter, Stream};

const PARAMS: &[Param] = &[
    Param {
        name: "label",
        kind: Kind::Option("--label"),
        required: false,
    },
    Param {
        name: "count",
        kind: Kind::Count("--count"),
        required: false,
    },
    Param {
        name: "check",
        kind: Kind::Flag("--check"),
        required: false,
    },
    Param {
        name: "input",
        kind: Kind::Positional,
        required: true,
    },
];
const LOCAL: Tool = Tool {
    name: "inspect",
    description: "Inspect a value",
    command: &["inspect"],
    effect: Effect::Local,
    params: PARAMS,
};

const RANGE: Tool = Tool {
    name: "range",
    description: "Inspect a range",
    command: &["range"],
    effect: Effect::Local,
    params: &[
        Param {
            name: "start",
            kind: Kind::Positional,
            required: false,
        },
        Param {
            name: "end",
            kind: Kind::Positional,
            required: false,
        },
    ],
};

#[derive(clap::Subcommand)]
enum Cli {
    Inspect {
        #[arg(long, default_value = "legacy")]
        label: String,
        #[arg(long)]
        count: Option<u64>,
        #[arg(long)]
        check: bool,
        input: String,
    },
    Range {
        start: Option<String>,
        end: Option<String>,
    },
    Private,
    Proposal {
        #[arg(long)]
        mcp_tool: String,
        #[arg(long)]
        mcp_input: String,
    },
}

fn child() -> ExitCode {
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("starts")
        .unwrap()
        .write_all(b"x")
        .unwrap();
    App::new("sample", "1", handle).run()
}

fn wait_for_release(input: &str) {
    fs::write(input, []).unwrap();
    let start = std::time::Instant::now();
    while !std::path::Path::new(&format!("{input}.go")).exists() {
        assert!(start.elapsed() < Duration::from_secs(12));
        thread::sleep(Duration::from_millis(5));
    }
}

fn handle(cmd: Cli, globals: &zunder::Globals) -> Outcome {
    if let Cli::Proposal {
        mcp_tool,
        mcp_input,
    } = cmd
    {
        assert_eq!(mcp_tool, "impact");
        assert!(globals.no_input);
        assert_eq!(globals.format, "json");
        assert_eq!(globals.schema, Some(zunder_output::Schema::V1));
        assert_eq!(io::stdin().read(&mut [0]).unwrap(), 0);
        let data: Value = serde_json::from_str(&mcp_input).unwrap();
        return Outcome::Success(
            json!({
                "schemaVersion":1, "command":"impact", "ok":true, "data":data
            })
            .to_string(),
        );
    }
    if let Cli::Range { start, end } = cmd {
        let data = json!({"start": start, "end": end});
        return Outcome::Success(
            json!({"command":"range","data":data,"ok":true,"schemaVersion":1}).to_string(),
        );
    }
    let Cli::Inspect {
        label,
        count,
        check,
        input,
    } = cmd
    else {
        panic!("unregistered")
    };
    assert_eq!(globals.format, "json");
    assert!(globals.no_input);
    let sensitive = [std::ffi::OsStr::new("synthetic-private-stderr")];
    let mut reporter = Reporter::new(
        io::stderr(),
        zunder_term::ReportOptions {
            sensitive: &sensitive,
            ..globals.into()
        },
    )
    .unwrap();
    assert!(
        !reporter
            .confirm(&mut io::stdin(), "Synthetic prompt")
            .unwrap()
    );
    assert_eq!(io::stdin().read(&mut [0]).unwrap(), 0);
    if matches!(input.as_str(), "nested" | "deadline") {
        let program = zunder::process::Program {
            path: &env::current_exe().unwrap(),
            args: &["nested-leaf".as_ref()],
            allow_env: &[],
        };
        if input == "deadline" {
            let result = program.run(&[], Instant::now() + Duration::from_secs(1), || false);
            assert!(matches!(result, Err(zunder::process::Failure::Timeout)));
        } else {
            let result = program.run(&[], Instant::now() + Duration::from_secs(8), || false);
            assert!(matches!(result, Err(zunder::process::Failure::Cancelled)));
        }
    } else if input == "wait-1" {
        fs::write(&input, []).unwrap();
        Command::new(env::current_exe().unwrap())
            .arg("leaf")
            .status()
            .unwrap();
    } else if input.starts_with("wait-") {
        let lock = fs::File::create(format!("{input}.lock")).unwrap();
        lock.lock().unwrap();
        wait_for_release(&input);
        fs::write(format!("{input}.done"), []).unwrap();
    }
    if input == "limit" || input == "over" {
        let doc = br#"{"command":"inspect","data":{},"ok":true,"schemaVersion":1}"#;
        io::stdout().write_all(doc).unwrap();
        io::copy(
            &mut io::repeat(b' ').take((32 << 20) - doc.len() as u64),
            &mut io::stdout(),
        )
        .unwrap();
        if input == "over" {
            eprint!("x");
        }
        return Outcome::Success(String::new());
    }
    if input == "duplicate-tail" {
        print!(
            r#"{{"command":"inspect","data":{{"k":"{}","\u006b":1}},"ok":true,"schemaVersion":1}}"#,
            "x".repeat(65536)
        );
        return Outcome::Success(String::new());
    }
    let raw = match input.as_str() {
        "empty" => Some(""),
        "partial" => Some("{"),
        "other-route" => Some(r#"{"schemaVersion":1,"command":"different","ok":true,"data":{}}"#),
        "wrong" => Some(r#"{"schemaVersion":1,"command":"inspect","ok":true,"data":[]}"#),
        "twice" => Some(r#"{"schemaVersion":1,"command":"inspect","ok":true,"data":{}} {}"#),
        "duplicate" => {
            Some(r#"{"schemaVersion":1,"command":"inspect","ok":false,"ok":true,"data":{}}"#)
        }
        "both" => Some(r#"{"schemaVersion":1,"command":"inspect","ok":true,"data":{},"error":{}}"#),
        "bad-diagnostic" => {
            let invalid =
                json!({"command":"inspect","schemaVersion":1,"ok":false,"error":{"code":"bad"}});
            println!("{invalid}");
            return Outcome::Error(String::new());
        }
        _ => None,
    };
    if let Some(text) = raw {
        return Outcome::Success(text.into());
    }
    let status = match input.as_str() {
        "report" | "padded" if check => 1,
        "finding" => 1,
        "error" | "large-error" => 2,
        "abort" | "large-abort" => 130,
        _ => 0,
    };
    let mut data = json!({
        "args":env::args().skip(1).collect::<Vec<_>>(),
        "label":label,"input":input,"count":count,"check":check
    });
    if label == "--output-schema=legacy" && check {
        assert_eq!(env::var("SAMPLE_MODE").unwrap(), "bound");
        assert_eq!(globals.schema, Some(zunder_output::Schema::V1));
    }
    if input == "numbers" {
        data = json!({
            "ratios": (1..=200).map(|i| f64::from(i) / 201.0).collect::<Vec<_>>(),
            "integers": [i64::MIN, 0, u64::MAX],
            "floats": [-0.0, 0.1, f64::MIN_POSITIVE, f64::MAX],
        });
    }
    // The empty string result occupies 251 bytes. ASCII adds two
    // bytes per character across both representations, a newline five.
    if input == "exact-budget" {
        data = json!({"value":"x".repeat(24448)+"\n"});
    }
    if input == "over-budget" {
        data = json!({"value":"x".repeat(24451)});
    }
    if input == "large" {
        data["value"] = json!("🙂".repeat(9000));
    }
    if input == "report" {
        let empty = br#"{"command":"inspect","data":{"report":""},"ok":true,"schemaVersion":1}"#;
        let size = count.unwrap() as usize - empty.len() - 1;
        data = json!({"report":"x".repeat(size)});
    }
    let result = if status >= 2 {
        reporter
            .log(
                zunder_term::Level::Error,
                "failure: synthetic-private-stderr",
            )
            .unwrap();
        let message = if matches!(input.as_str(), "large-error" | "large-abort") {
            "\"".repeat(65536)
        } else {
            "Unavailable".into()
        };
        Err(zunder_diagnostic::Diagnostic::new(
            "probe.error",
            message,
            "Retry",
        ))
    } else {
        Ok(data)
    };
    let matches = with_output(clap::Command::new("sample"))
        .try_get_matches_from(
            env::args_os()
                .skip(1)
                .filter(|word| word != "--check")
                .take(5),
        )
        .unwrap();
    let output = Output::Formatted {
        default: "human",
        extra: &[],
        json: Json::New,
    };
    let mut document = Vec::new();
    let code = output
        .run(
            &matches,
            "inspect",
            &mut CheckedWriter::new(Stream::Stdout, &mut document),
            || zunder_output::Outcome { status, result },
            |_, _| unreachable!(),
        )
        .unwrap();
    if input == "report" {
        assert_eq!(document.len() as u64, count.unwrap());
    }
    if input == "padded" || input == "bad-tail" {
        document.resize(count.unwrap() as usize, b' ');
        if input == "bad-tail" {
            document.push(b'{');
        }
    }
    if input == "numbers" {
        fs::write("original.json", &document).unwrap();
    }
    io::stdout().write_all(&document).unwrap();
    match code {
        0 if input == "mismatch" => Outcome::Error("synthetic-private-stderr".into()),
        0 => Outcome::Success(String::new()),
        1 => Outcome::Finding(String::new()),
        2 => Outcome::Error("human only".into()),
        130 => Outcome::Abort("human only".into()),
        _ => unreachable!(),
    }
}

struct Client {
    dir: tempfile::TempDir,
    server: Child,
    replies: Receiver<String>,
    next_request: u64,
    killed: bool,
}
impl Client {
    fn new() -> Self {
        Self::start("serve")
    }
    fn start(mode: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut server = Command::new(env::current_exe().unwrap())
            .arg(mode)
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let reader = BufReader::new(server.stdout.take().unwrap());
        let (tx, replies) = mpsc::channel();
        thread::spawn(move || {
            for line in reader.lines() {
                tx.send(line.unwrap()).unwrap();
            }
        });
        Self {
            dir,
            server,
            replies,
            next_request: 0,
            killed: false,
        }
    }
    fn send(&mut self, request: Value) {
        writeln!(self.server.stdin.as_mut().unwrap(), "{request}").unwrap();
    }
    fn read(&self) -> Value {
        let line = self.replies.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(!line.contains("synthetic-private-stderr"));
        serde_json::from_str(&line).unwrap()
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_request += 1;
        let id = format!("request-{}", self.next_request);
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        let reply = self.read();
        assert_eq!(reply["id"], id);
        reply
    }
    fn starts(&self) -> usize {
        fs::read(self.dir.path().join("starts"))
            .unwrap_or_default()
            .len()
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        drop(self.server.stdin.take());
        if thread::panicking() {
            let _ = self.server.kill();
        }
        let status = self.server.wait().unwrap();
        if !thread::panicking() {
            assert_eq!(status.success(), !self.killed);
            assert_eq!(
                self.server.stderr.take().unwrap().read(&mut [0]).unwrap(),
                0
            );
            assert!(matches!(
                self.replies.recv_timeout(Duration::from_secs(2)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ));
        }
    }
}

fn proposal_definition() -> Value {
    json!({
        "name":"impact", "description":"Inspect a proposed change",
        "annotations":{"readOnlyHint":true},
        "inputSchema":{"type":"object","additionalProperties":false,
          "properties":{"paths":{"type":"array","items":{"type":"string"}},
                        "message":{"type":"string"}},"required":["message"]}
    })
}

fn json_adapter() {
    let mut c = Client::start("json-server");
    let meta = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28",
                      "io.modelcontextprotocol/clientCapabilities":{}});
    let invalid = c.request("initialize", json!({"protocolVersion":"2025-11-25"}));
    assert_eq!(invalid["error"]["code"], -32602);
    let discovered = c.request("server/discover", json!({"_meta": meta}));
    let info = &discovered["result"];
    assert_eq!(
        info["supportedVersions"],
        json!(["2026-07-28", "2025-11-25", "2025-06-18"])
    );
    assert_eq!(info["cacheScope"], "private");
    assert_eq!(info["ttlMs"], 0);
    assert_eq!(
        info["_meta"]["io.modelcontextprotocol/serverInfo"],
        json!({"name":"sample","version":"1"})
    );
    let list = c.request("tools/list", json!({"_meta":meta}));
    assert_eq!(list["result"]["tools"], json!([proposal_definition()]));
    let values =
        json!({"paths":["repo name","--help","./a\u{0}b"],"message":"first\n--format human"});
    let call = c.request(
        "tools/call",
        json!({"name":"impact","arguments":values,"_meta":meta}),
    );
    assert_eq!(
        call["result"]["structuredContent"]["data"], values,
        "{call}"
    );
    assert_eq!(call["result"]["_meta"], info["_meta"]);
    assert_eq!(c.request("ping", json!({}))["result"], json!({}));
    assert_eq!(c.starts(), 1);
}

fn adapters() {
    let mut c = Client::new();
    for version in ["2025-06-18", "2025-11-25", "2026-07-28"] {
        let modern = version == "2026-07-28";
        let mut params = json!({});
        if modern {
            params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":version,"io.modelcontextprotocol/clientCapabilities":{}});
        } else {
            c.request("initialize", json!({"protocolVersion":version}));
        }
        let list = c.request("tools/list", params.clone());
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[1]["name"], "range");
        let range = &tools[1]["inputSchema"];
        assert_eq!(range["required"], json!([]));
        assert_eq!(range["dependentRequired"], json!({"end":["start"]}));
        assert_eq!(tools[0]["name"], "inspect");
        assert!(tools[0].get("outputSchema").is_none());
        let schema = &tools[0]["inputSchema"];
        assert_eq!(schema["required"], json!(["input"]));
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["properties"]["count"]["minimum"], 0);
        params["name"] = json!("private");
        assert_eq!(
            c.request("tools/call", params.clone())["error"]["code"],
            -32602
        );
        params["name"] = json!("inspect");
        params["arguments"] =
            json!({"input":"--no-input","label":"--format=human","count":2,"check":true});
        let reply = c.request("tools/call", params);
        let result = &reply["result"];
        assert_eq!(result["isError"], false, "{reply}");
        assert_eq!(result.get("resultType").is_some(), modern);
        let data = &result["structuredContent"]["data"];
        assert_eq!(
            data["args"],
            json!([
                "inspect",
                "--format",
                "json",
                "--output-schema",
                "v1",
                "--no-input",
                "--label=--format=human",
                "--count=2",
                "--check",
                "--",
                "--no-input"
            ])
        );
        assert_eq!(data["label"], "--format=human");
        assert_eq!(data["input"], "--no-input");
    }
    for args in [
        json!({}),
        json!({"input":true}),
        json!({"input":"x","extra":0}),
        json!({"input":"x","check":"true"}),
        json!({"input":"x","count":-1}),
        json!({"input":"x\n"}),
        json!({"input":"é".repeat(2048)+"x"}),
    ] {
        assert_eq!(
            c.request("tools/call", json!({"name":"inspect","arguments":args}))["result"]["isError"],
            true
        );
    }
    assert_eq!(c.starts(), 3);
    let r = c.request(
        "tools/call",
        json!({"name":"inspect","arguments":{"input":"é".repeat(2048)}}),
    );
    assert_eq!(r["result"]["structuredContent"]["data"]["label"], "legacy");
    assert_eq!(c.starts(), 4);
}

fn optional_positionals() {
    let mut c = Client::new();
    c.request("initialize", json!({"protocolVersion":"2025-11-25"}));
    let reply = c.request(
        "tools/call",
        json!({"name":"range","arguments":{"end":"tip"}}),
    );
    assert_eq!(reply["result"]["isError"], true, "{reply}");
    assert_eq!(c.starts(), 0);

    for (args, expected) in [
        (json!({}), json!({"start":null,"end":null})),
        (json!({"start":"base"}), json!({"start":"base","end":null})),
        (
            json!({"end":"tip","start":"base"}),
            json!({"start":"base","end":"tip"}),
        ),
    ] {
        let reply = c.request("tools/call", json!({"name":"range","arguments":args}));
        assert_eq!(reply["result"]["structuredContent"]["data"], expected);
    }
    assert_eq!(c.starts(), 3);
}

fn outcomes() {
    let mut c = Client::new();
    c.request("initialize", json!({"protocolVersion":"2025-11-25"}));
    let mut call = |input: &str| {
        c.request(
            "tools/call",
            json!({"name":"inspect","arguments":{"input":input}}),
        )["result"]
            .take()
    };
    for (input, status) in [("finding", 1), ("error", 2), ("abort", 130), ("ok", 0)] {
        let r = call(input);
        assert_eq!(r["isError"], status >= 2);
        assert_eq!(r["_meta"]["exitCode"], status);
        let doc = &r["structuredContent"];
        assert_eq!(doc["ok"], status < 2);
        if status >= 2 {
            assert_eq!(doc["error"]["code"], "probe.error");
        }
        assert_eq!(
            serde_json::from_str::<Value>(r["content"][0]["text"].as_str().unwrap()).unwrap(),
            *doc
        );
    }
    for input in [
        "empty",
        "partial",
        "wrong",
        "twice",
        "duplicate",
        "both",
        "bad-diagnostic",
        "mismatch",
    ] {
        let result = call(input);
        assert_eq!(result["isError"], true, "{input}");
        assert!(result.get("structuredContent").is_none());
    }
    for (input, status) in [("large", 0), ("large-error", 2), ("large-abort", 130)] {
        let result = call(input);
        assert!(result.to_string().len() <= 48 * 1024);
        assert_eq!(result["isError"], status >= 2);
        assert_eq!(result["_meta"]["exitCode"], status);
        assert!(result.get("structuredContent").is_none());
        assert!(
            result["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("incomplete")
        );
    }
    assert_eq!(call("limit")["isError"], false);
    assert_eq!(call("over")["isError"], true);
    assert_eq!(call("again")["isError"], false);
}

impl Client {
    fn scheduled() -> Self {
        let mut c = Self::start("scheduled");
        c.request("initialize", json!({"protocolVersion":"2025-11-25"}));
        c
    }
    fn call(&mut self, id: Value, name: &str, input: &str) {
        self.send(json!({
            "jsonrpc":"2.0","id":id,"method":"tools/call",
            "params":{"name":name,"arguments":{"input":input}}
        }));
    }
    fn cancel(&mut self, id: Value) {
        self.send(
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}}),
        );
    }
    fn barrier(&self, marker: &str) {
        let start = std::time::Instant::now();
        while !self.dir.path().join(marker).exists() {
            assert!(start.elapsed() < Duration::from_secs(5), "missing {marker}");
            thread::sleep(Duration::from_millis(5));
        }
    }
    fn release(&self, input: &str) {
        fs::write(self.dir.path().join(format!("{input}.go")), []).unwrap();
    }
}

fn scheduling() {
    let mut c = Client::scheduled();
    c.call(json!("failed"), "unspawnable", "x");
    let failed = c.read();
    assert_eq!(failed["result"]["isError"], true);
    assert_eq!(c.starts(), 0);
    c.call(json!("1"), "remote", "wait-remote");
    for id in 1..=3 {
        c.call(json!(id), "inspect", &format!("wait-{id}"));
    }
    c.call(json!(4), "change", "wait-first");
    for marker in ["wait-remote", "wait-1", "wait-2", "wait-3", "wait-first"] {
        c.barrier(marker);
    }
    c.barrier("leaf-ready");
    c.call(json!(4), "change", "duplicate");
    assert_eq!(c.read()["error"]["code"], -32600);
    c.call(json!(5), "change", "wait-next");
    c.call(json!(6), "change", "wait-last");
    c.call(json!(7), "inspect", "wait-queued");
    for id in 8..32 {
        c.call(
            json!(id),
            if id == 8 { "change" } else { "inspect" },
            "never",
        );
    }
    c.call(json!(32), "change", "excess");
    let reply = c.read();
    assert_eq!(reply["id"], 32);
    assert_eq!(reply["result"]["isError"], true);
    assert_eq!(c.starts(), 5);

    for id in 8..32 {
        c.cancel(json!(id));
    }
    c.cancel(json!(1));
    c.cancel(json!("1"));
    c.cancel(json!(4));
    c.barrier("wait-queued");
    assert_eq!(c.starts(), 6);
    c.release("wait-first");
    c.barrier("wait-next");
    c.barrier("wait-first.done");
    assert_eq!(c.starts(), 7);
    c.release("wait-next");
    assert_eq!(c.read()["id"], 5);
    c.barrier("wait-last");
    for name in [
        "wait-last",
        "wait-2",
        "wait-3",
        "wait-remote",
        "wait-queued",
    ] {
        c.release(name);
    }
    let mut ids: Vec<_> = (0..4).map(|_| c.read()["id"].as_u64().unwrap()).collect();
    ids.sort();
    assert_eq!(ids, [2, 3, 6, 7]);
    c.barrier("wait-remote.done");
    assert!(!c.dir.path().join("wait-1.done").exists());
    assert_eq!(c.starts(), 8);
    fs::File::open(c.dir.path().join("leaf-lock"))
        .unwrap()
        .try_lock()
        .expect("cancelled descendant is still running");
}

fn nested_deadline() {
    let mut c = Client::scheduled();
    c.call(json!(0), "inspect", "deadline");
    c.barrier("nested-ready");
    let reply = c.read();
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    fs::File::open(c.dir.path().join("nested-lock"))
        .unwrap()
        .try_lock()
        .expect("nested deadline left a child running");
}

fn nested_cancellation(eof: bool) {
    let mut c = Client::scheduled();
    c.call(json!(0), "inspect", "nested");
    c.call(json!(1), "remote", "wait-remote");
    c.barrier("wait-remote");
    c.barrier("nested-ready");
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(c.dir.path().join("nested-lock"))
        .unwrap();
    assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
    if eof {
        drop(c.server.stdin.take());
    } else {
        c.cancel(json!(0));
        c.request("ping", json!({}));
    }
    let start = Instant::now();
    while let Err(err) = lock.try_lock() {
        assert!(matches!(err, fs::TryLockError::WouldBlock));
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "nested program survived"
        );
        thread::sleep(Duration::from_millis(5));
    }
    c.release("nested-ready");
    c.release("wait-remote");
    if !eof {
        assert_eq!(c.read()["id"], 1);
    }
    drop(c.server.stdin.take());
    assert!(c.server.wait().unwrap().success());
    c.barrier("wait-remote.done");
    assert!(!c.dir.path().join("nested-done").exists());
}

fn eof() {
    let mut c = Client::scheduled();
    c.call(json!(0), "inspect", "wait-local");
    c.call(json!(1), "remote", "wait-remote");
    c.call(json!(2), "change", "wait-change");
    for name in ["wait-local", "wait-remote", "wait-change"] {
        c.barrier(name);
    }
    c.call(json!(3), "change", "queued");
    let incomplete = json!({
        "jsonrpc":"2.0","id":4,"method":"tools/call",
        "params":{"name":"inspect","arguments":{"input":"partial-frame"}}
    });
    write!(c.server.stdin.take().unwrap(), "{incomplete}").unwrap();

    // The local read owns this lock until stopped. Wait for EOF cancellation
    // before allowing the other children to finish.
    wait_for_local_stop(&c);
    c.release("wait-remote");
    c.release("wait-change");
    assert!(c.server.wait().unwrap().success());
    c.barrier("wait-change.done");
    c.barrier("wait-remote.done");
    assert_eq!(c.starts(), 3);
    assert!(!c.dir.path().join("wait-local.done").exists());
}

// Abrupt termination skips the server's destructors. In particular, closing
// the last Windows job handle must not interrupt an already running change.
fn killed_server() {
    let mut c = Client::scheduled();
    c.call(json!(0), "remote", "wait-remote");
    c.call(json!(1), "change", "wait-change");
    c.barrier("wait-remote");
    c.barrier("wait-change");
    #[cfg(windows)]
    {
        c.call(json!(2), "inspect", "wait-local");
        c.barrier("wait-local");
    }
    c.call(json!(3), "change", "queued");
    c.request("ping", json!({}));
    let started = 2 + usize::from(cfg!(windows));
    assert_eq!(c.starts(), started);
    c.server.kill().unwrap();
    c.killed = true;
    assert!(!c.server.wait().unwrap().success());
    #[cfg(windows)]
    wait_for_local_stop(&c);
    // Neither surviving command may keep the server's output pipe open.
    assert!(matches!(
        c.replies.recv_timeout(Duration::from_secs(3)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    for name in ["wait-remote", "wait-change"] {
        c.release(name);
        c.barrier(&format!("{name}.done"));
    }
    assert!(!c.dir.path().join("wait-local.done").exists());
    assert_eq!(c.starts(), started);
}

fn wait_for_local_stop(c: &Client) {
    let marker = fs::File::options()
        .read(true)
        .write(true)
        .open(c.dir.path().join("wait-local.lock"))
        .unwrap();
    let start = std::time::Instant::now();
    while marker.try_lock().is_err() {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(5));
    }
}

// Stall the next complete reply independently of the OS pipe capacity.
struct GatedOutput;

impl Write for GatedOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if fs::remove_file("stall").is_ok()
            || (bytes.len() > 48 * 1024 && fs::remove_file("stall-large").is_ok())
        {
            wait_for_release("writing");
            if std::path::Path::new("fail").exists() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
        }
        io::stdout().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        io::stdout().flush()
    }
}

fn stalled_output(action: &str) {
    let mut c = Client::scheduled();
    c.call(json!(0), "inspect", "wait-local");
    c.call(json!(1), "change", "wait-first");
    c.call(json!(2), "change", "queued");
    c.barrier("wait-local");
    c.barrier("wait-first");
    c.request("ping", json!({}));
    fs::write(c.dir.path().join("stall"), []).unwrap();
    c.release("wait-first");
    c.barrier("writing");
    assert_eq!(c.starts(), 2);

    match action {
        "cancel" => {
            c.cancel(json!(2));
            c.cancel(json!(0));
        }
        "eof" => drop(c.server.stdin.take()),
        "fail" => {
            fs::write(c.dir.path().join("fail"), []).unwrap();
            c.release("writing");
        }
        _ => unreachable!(),
    }
    // The local child releases its lock only after cancellation is processed.
    wait_for_local_stop(&c);
    if action != "fail" {
        c.release("writing");
        assert_eq!(c.read()["id"], 1);
    }
    if action == "cancel" {
        c.call(json!(3), "change", "later");
        assert_eq!(c.read()["id"], 3);
    }
    drop(c.server.stdin.take());
    assert!(c.server.wait().unwrap().success());
    assert_eq!(c.starts(), if action == "cancel" { 3 } else { 2 });
}

fn ping_before_cancellation(stalled_tool: &str, eof: bool) {
    let mut c = Client::scheduled();
    c.call(json!(0), "inspect", "wait-local");
    c.call(json!(1), "change", "wait-first");
    c.barrier("wait-local");
    c.barrier("wait-first");
    fs::write(c.dir.path().join("stall-large"), []).unwrap();
    c.call(json!(2), stalled_tool, "exact-budget");
    c.call(json!(3), "change", "wait-third");
    if stalled_tool == "inspect" {
        c.cancel(json!(1));
    } else {
        c.request("ping", json!({}));
        c.release("wait-first");
        assert_eq!(c.read()["id"], 1);
    }
    c.barrier("writing");
    assert_eq!(c.starts(), 3);

    for id in 4..=6 {
        c.send(json!({"jsonrpc":"2.0","id":id,"method":"ping"}));
    }
    c.call(json!(2), "change", "duplicate");
    if eof {
        drop(c.server.stdin.take());
    } else {
        c.cancel(json!(3));
        c.cancel(json!(0));
    }
    // A stopped local child proves the reader got past the pings.
    wait_for_local_stop(&c);
    c.release("wait-third");
    if stalled_tool == "inspect" {
        c.release("wait-first");
        c.barrier("wait-first.done");
    }
    c.release("writing");
    let reply = c.read();
    assert_eq!(reply["id"], 2);
    assert_eq!(reply["result"].to_string().len(), 48 * 1024);
    for id in 4..=6 {
        assert_eq!(c.read(), json!({"jsonrpc":"2.0","id":id,"result":{}}));
    }
    let duplicate = c.read();
    assert_eq!(duplicate["id"], 2);
    assert_eq!(duplicate["error"]["code"], -32600);
    if !eof {
        // A later change must pass the cancelled one before we close stdin.
        c.call(json!(7), "change", "later");
        assert_eq!(c.read()["id"], 7);
        drop(c.server.stdin.take());
    }
    assert!(c.server.wait().unwrap().success());
    assert_eq!(c.starts(), if eof { 3 } else { 4 });
    assert!(!c.dir.path().join("wait-third").exists());
    assert!(!c.dir.path().join("wait-third.done").exists());
}

fn broken_ping_output() {
    let mut c = Client::scheduled();
    c.call(json!(0), "inspect", "wait-local");
    c.call(json!(1), "change", "wait-first");
    c.call(json!(2), "change", "queued");
    c.barrier("wait-local");
    c.barrier("wait-first");
    fs::write(c.dir.path().join("stall"), []).unwrap();
    c.send(json!({"jsonrpc":"2.0","id":3,"method":"ping"}));
    c.barrier("writing");
    c.send(json!({"jsonrpc":"2.0","id":4,"method":"ping"}));
    fs::write(c.dir.path().join("fail"), []).unwrap();
    c.release("writing");
    wait_for_local_stop(&c);
    c.release("wait-first");
    drop(c.server.stdin.take());
    assert!(c.server.wait().unwrap().success());
    c.barrier("wait-first.done");
    assert_eq!(c.starts(), 2);
}

fn numeric_round_trip() {
    let mut c = Client::scheduled();
    c.call(json!(1), "inspect", "numbers");
    let reply = c.read();
    let result = &reply["result"];
    let original = fs::read_to_string(c.dir.path().join("original.json")).unwrap();
    // Parsing the reference with the same decoder could hide rounding errors.
    let expected = original.trim_end();
    assert_eq!(result["content"][0]["text"].as_str().unwrap(), expected);
    assert_eq!(result["structuredContent"].to_string(), expected);
}

fn oversized_changes() {
    let mut c = Client::scheduled();
    let limit = 32 << 20;
    let mut starts = 0;
    let mut call = |input: &str, count: u64, finding: bool| {
        let args = json!({"input":input,"count":count,"check":finding});
        let mut reply = c.request("tools/call", json!({"name":"change","arguments":args}));
        starts += 1;
        assert_eq!(c.starts(), starts);
        reply["result"].take()
    };
    for finding in [false, true] {
        for size in [limit, limit + 1] {
            let result = call("report", size, finding);
            assert_eq!(result["isError"], false, "{size} bytes, finding={finding}");
            assert_eq!(result["_meta"]["exitCode"], u8::from(finding));
            assert!(result.get("structuredContent").is_none());
            assert!(
                result["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .contains("incomplete")
            );
            assert!(result.to_string().len() <= 48 * 1024);
        }
        let padded = call("padded", limit + 1, finding);
        assert_eq!(padded["isError"], false);
        assert_eq!(padded["_meta"]["exitCode"], u8::from(finding));
        let text = padded["content"][0]["text"].as_str().unwrap();
        assert_eq!(padded["structuredContent"]["data"]["input"], "padded");
        assert_eq!(
            serde_json::from_str::<Value>(text).unwrap(),
            padded["structuredContent"]
        );
    }
    let bad = call("bad-tail", limit, false);
    assert_eq!(bad["isError"], true);
    assert_eq!(bad["_meta"]["exitCode"], 0);
    assert!(bad.get("structuredContent").is_none());
    assert_eq!(call("duplicate-tail", 1, false)["isError"], true);
    assert_eq!(call("again", 1, false)["isError"], false);
}

fn presentation_boundary() {
    let mut c = Client::new();
    c.request("initialize", json!({"protocolVersion":"2025-11-25"}));
    let mut call = |input: &str| {
        c.request(
            "tools/call",
            json!({"name":"inspect","arguments":{"input":input}}),
        )["result"]
            .take()
    };
    let exact = call("exact-budget");
    assert_eq!(exact.to_string().len(), 48 * 1024);
    let doc = &exact["structuredContent"];
    assert_eq!(doc["data"]["value"].as_str().unwrap().len(), 24449);
    assert_eq!(
        serde_json::from_str::<Value>(exact["content"][0]["text"].as_str().unwrap()).unwrap(),
        *doc
    );
    let over = call("over-budget");
    assert!(over.get("structuredContent").is_none());
    assert!(over.to_string().len() <= 48 * 1024);
}

fn compatible_server() {
    use zunder_mcp::{Arguments, CommandTool};
    let mut child = Command::new("not-a-program");
    child.env("SAMPLE_MODE", "bound");
    let server = Server {
        name: "sample",
        version: "1",
        tools: &[],
    };
    server.session().legacy_clients().progress().child_environment(&child)
        .command_tool(CommandTool {
            definition: json!({"name":"lookup","annotations":{"readOnlyHint":true},"inputSchema":{"type":"object"}}),
            command: &["inspect"],
            effect: Effect::Local,
            bind: Box::new(|fields| {
                let input = fields.get("input").and_then(Value::as_str).ok_or("Missing input")?;
                if fields.len() != 1 { return Err("Unexpected field".into()); }
                Ok(Arguments {
                    words: vec!["--check"],
                    options: vec![("--label", "--output-schema=legacy".into())],
                    positional: vec![input.to_owned()],
                })
            }),
            present: Box::new(|report, modern| {
                assert!(!String::from_utf8_lossy(&report.stderr).contains("synthetic-private-stderr"));
                let mut data = report.document["data"].clone();
                if report.code >= 2 {
                    data = report.document["error"].clone();
                }
                json!({"content":[{"type":"text","text":data.to_string()}],"isError":report.code >= 2, "modern":modern})
            }),
        })
        .serve(io::stdin().lock(), GatedOutput).unwrap();
}

fn bound_commands() {
    let mut client = Client::start("bound");
    for version in ["2025-11-25", "2025-06-18"] {
        let reply = client.request("initialize", json!({"protocolVersion":version}));
        assert_eq!(reply["result"]["protocolVersion"], version);
        let tools = client.request("tools/list", json!({"cursor":null,"_meta":null}));
        assert_eq!(tools["result"]["tools"][0]["name"], "lookup");
    }
    let params = |value: &str| json!({"name":"lookup","arguments":{"input":value}});
    for value in ["x".repeat(4097), "with\nnewline".to_string()] {
        assert_eq!(
            client.request("tools/call", params(&value))["result"]["isError"],
            true
        );
    }
    assert_eq!(client.starts(), 0);
    let mut call = params("--help");
    call["_meta"] = json!({"progressToken":7,"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}});
    client.send(json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":call}));
    for step in [0, 1] {
        let reply = client.read();
        assert_eq!(reply["method"], "notifications/progress");
        assert_eq!(reply["params"]["progressToken"], 7);
        assert_eq!(reply["params"]["progress"], step);
    }
    let tool = client.read();
    assert_eq!(tool["id"], 9);
    assert_eq!(tool["result"]["modern"], true, "{tool}");
    let body: Value =
        serde_json::from_str(tool["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["label"], "--output-schema=legacy");
    assert_eq!(body["input"], "--help");
    assert_eq!(
        body["args"],
        json!([
            "inspect",
            "--check",
            "--format",
            "json",
            "--output-schema",
            "v1",
            "--no-input",
            "--label=--output-schema=legacy",
            "--",
            "--help"
        ])
    );
    assert_eq!(client.starts(), 1);
    for value in ["error", "partial", "duplicate-tail", "other-route"] {
        let failed = client.request("tools/call", params(value));
        assert_eq!(failed["result"]["isError"], true);
    }
    let next = client.request("tools/call", params("finding"));
    assert_eq!(next["result"]["isError"], false);
    assert_eq!(client.starts(), 6);
}

fn main() -> ExitCode {
    match env::args().nth(1).as_deref() {
        Some("nested-leaf") => {
            assert!(env::var_os("_ZUNDER_MCP_PROGRAMS").is_none());
            let lock = fs::File::create("nested-lock").unwrap();
            lock.lock().unwrap();
            wait_for_release("nested-ready");
            fs::write("nested-done", []).unwrap();
            ExitCode::SUCCESS
        }
        Some("leaf") => {
            let lock = fs::File::create("leaf-lock").unwrap();
            lock.lock().unwrap();
            fs::write("leaf-ready", []).unwrap();
            thread::sleep(Duration::from_secs(8));
            ExitCode::SUCCESS
        }
        Some("scheduled") => {
            let tools = [
                LOCAL,
                Tool {
                    name: "unspawnable",
                    command: &["invalid\0word"],
                    ..LOCAL
                },
                Tool {
                    name: "remote",
                    effect: Effect::Remote,
                    ..LOCAL
                },
                Tool {
                    name: "change",
                    effect: Effect::Change {
                        destructive: true,
                        idempotent: false,
                        open_world: false,
                    },
                    ..LOCAL
                },
            ];
            let result = Server {
                name: "sample",
                version: "1",
                tools: &tools,
            }
            .serve(io::stdin().lock(), GatedOutput);
            if std::path::Path::new("fail").exists() {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
            } else {
                result.unwrap();
            }
            ExitCode::SUCCESS
        }
        Some("bound") => {
            compatible_server();
            ExitCode::SUCCESS
        }
        Some("json-server") => {
            Server {
                name: "sample",
                version: "1",
                tools: &[],
            }
            .session()
            .strict()
            .private_catalog()
            .compact_metadata()
            .json_tool(JsonTool {
                command: &["proposal"],
                definition: proposal_definition(),
                effect: Effect::Local,
            })
            .serve(io::stdin().lock(), io::stdout())
            .unwrap();
            ExitCode::SUCCESS
        }
        Some("serve") => {
            Server {
                name: "sample",
                version: "1",
                tools: &[LOCAL, RANGE],
            }
            .serve(io::stdin().lock(), io::stdout())
            .unwrap();
            ExitCode::SUCCESS
        }
        Some("inspect" | "range" | "private" | "proposal") => child(),
        _ => {
            nested_cancellation(false);
            nested_cancellation(true);
            nested_deadline();
            oversized_changes();
            optional_positionals();
            for action in ["cancel", "eof", "fail"] {
                stalled_output(action);
            }
            for stalled_tool in ["change", "inspect"] {
                ping_before_cancellation(stalled_tool, false);
                ping_before_cancellation(stalled_tool, true);
            }
            broken_ping_output();
            bound_commands();
            json_adapter();
            adapters();
            outcomes();
            numeric_round_trip();
            presentation_boundary();
            scheduling();
            eof();
            killed_server();
            ExitCode::SUCCESS
        }
    }
}
