use crate::scan::markers;
use std::{
    env, fs,
    io::{self, Read, Write},
    os::fd::AsFd,
    process::ExitCode,
    time::{Duration, Instant},
};
use zunder::{
    App, Globals, Outcome,
    process::{Delivery, Event, Hook, Program, Run},
    update::{Client, Error, Product, Response, Transport},
};
use zunder_diagnostic::Diagnostic;
use zunder_mcp::{Effect, Server, Tool};
use zunder_output::{Json, Output, with_output};
use zunder_term::{CheckedWriter, Level, ReportOptions, Reporter, Stream};

struct Receiver;
impl Transport for Receiver {
    type Body = &'static [u8];

    fn get(&mut self, _: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
        unreachable!()
    }

    fn post(&mut self, url: &str, body: &[u8], _: Instant) -> Result<u16, Error> {
        assert!(url == "https://sample.invalid/finish");
        fs::write("url.event", body)?;
        Ok(503)
    }
}

// The MCP server and hook runner consume these streams privately. Redirect
// both descriptors before running the sample, then forward the complete bytes.
pub fn capture(source: &str, run: fn() -> ExitCode) -> ExitCode {
    let mut out = fs::File::from(io::stdout().as_fd().try_clone_to_owned().unwrap());
    let mut err = fs::File::from(io::stderr().as_fd().try_clone_to_owned().unwrap());
    let stdout = format!("{source}.stdout");
    let stderr = format!("{source}.stderr");
    rustix::stdio::dup2_stdout(fs::File::create_new(&stdout).unwrap()).unwrap();
    rustix::stdio::dup2_stderr(fs::File::create_new(&stderr).unwrap()).unwrap();

    let status = run();
    io::stdout().flush().unwrap();
    io::stderr().flush().unwrap();
    io::copy(&mut fs::File::open(stdout).unwrap(), &mut out).unwrap();
    io::copy(&mut fs::File::open(stderr).unwrap(), &mut err).unwrap();
    status
}

fn direct_write(source: &str) {
    let Ok(channel) = fs::read_to_string("inject") else {
        return;
    };
    let dir = env::current_dir().unwrap();
    let marker = &markers(dir.file_name().unwrap().to_str().unwrap())[0];
    if channel == format!("{source}.stdout") {
        println!("{marker}");
    } else if channel == format!("{source}.stderr") {
        eprintln!("{marker}");
    }
}

pub fn hook() -> ExitCode {
    let mut event = Vec::new();
    io::stdin().read_to_end(&mut event).unwrap();
    fs::write("command.event", &event).unwrap();
    assert!(
        ["GH_TOKEN", "GIT_CONFIG_VALUE_0", "GIT_CONFIG_PARAMETERS"]
            .iter()
            .all(|key| env::var_os(key).is_none())
    );
    io::stdout().write_all(&event).unwrap();
    eprintln!("delivery rejected");
    direct_write("hook");
    ExitCode::from(7)
}

#[derive(clap::Subcommand)]
enum Cli {
    Inspect,
}

fn inspect(globals: &Globals, stdout: &mut Vec<u8>, stderr: &mut Vec<u8>) -> Outcome {
    let expected = markers(&env::var("SAMPLE_NONCE").unwrap());
    let token = env::var("GH_TOKEN").unwrap();
    let value = env::var("GIT_CONFIG_VALUE_0").unwrap();
    let parameters = env::var("GIT_CONFIG_PARAMETERS").unwrap();
    let indexed = value.strip_prefix("Authorization: Bearer ").unwrap();
    let quoted = parameters
        .strip_prefix("'http.extraHeader'='Authorization: Bearer ")
        .and_then(|v| v.strip_suffix("'"))
        .unwrap();
    let sensitive = [token.as_str(), indexed, quoted];
    assert!(sensitive == expected);
    assert!(env::var("GIT_CONFIG_COUNT").unwrap() == "1");
    assert!(env::var("GIT_CONFIG_KEY_0").unwrap() == "http.extraHeader");
    fs::write("inputs.present", b"yes").unwrap();

    let mut reporter = Reporter::new(
        stderr,
        ReportOptions {
            sensitive: &sensitive.map(AsRef::as_ref),
            ..globals.into()
        },
    )
    .unwrap();
    reporter
        .log(Level::Debug, &format!("inspect {token} {indexed} {quoted}"))
        .unwrap();

    let product = Product::new("tools/sample", "sample", "host", "v").unwrap();
    let mut client = Client::new(&product, Receiver);
    let exe = env::current_exe().unwrap();
    let timeout = Duration::from_secs(3);
    let fields = [
        ("code", "sample.denied"),
        ("token", token.as_str()),
        ("indexed", indexed),
        ("quoted", quoted),
    ];
    let failure = Run {
        tool: "sample",
        offline: false,
        lock: None,
        hooks: &mut [
            Hook {
                event: "finish",
                authorized: true,
                timeout,
                delivery: Delivery::Url {
                    url: "https://sample.invalid/finish",
                    client: &mut client,
                },
            },
            Hook {
                event: "finish",
                authorized: true,
                timeout,
                delivery: Delivery::Command(Program {
                    path: &exe,
                    args: &["hook".as_ref()],
                    allow_env: &[],
                }),
            },
        ],
    }
    .execute(
        &mut reporter,
        || false,
        || {
            (
                Diagnostic::new("sample.denied", "Inspection failed", "Check access"),
                Event {
                    name: "finish",
                    fields: &fields,
                    sensitive: &sensitive,
                },
            )
        },
    )
    .unwrap();

    if globals.format != "json" {
        return Outcome::Error(format!("{failure}\n"));
    }
    // App routes Error to stderr. Deliver the v1 document on stdout first.
    let matches = with_output(clap::Command::new("inspect")).get_matches_from(["inspect"]);
    let status = Output::Formatted {
        default: &globals.format,
        extra: &[],
        json: Json::New,
    }
    .run(
        &matches,
        "inspect",
        &mut CheckedWriter::new(Stream::Stdout, stdout),
        || zunder_output::Outcome::<()> {
            status: 2,
            result: Err(failure),
        },
        |_, _| unreachable!(),
    )
    .unwrap();
    assert_eq!(status, 2);
    Outcome::Error(String::new())
}

pub fn cli() -> ExitCode {
    let (mut out, mut logs) = (Vec::new(), Vec::new());
    let (mut app_out, mut app_err) = (Vec::new(), Vec::new());
    let code = App::new("sample", "1.0.0", |Cli::Inspect, globals| {
        inspect(globals, &mut out, &mut logs)
    })
    .run_from(env::args_os(), &mut app_out, &mut app_err);
    out.extend(app_out);
    logs.extend(app_err);
    io::stdout().write_all(&out).unwrap();
    io::stderr().write_all(&logs).unwrap();
    direct_write("child");
    code
}

pub fn serve() {
    Server {
        name: "sample",
        version: "1.0.0",
        tools: &[Tool {
            name: "inspect",
            description: "Inspect",
            effect: Effect::Local,
            command: &["inspect", "-vv"],
            params: &[],
        }],
    }
    .serve(io::stdin().lock(), io::stdout())
    .unwrap();
}
