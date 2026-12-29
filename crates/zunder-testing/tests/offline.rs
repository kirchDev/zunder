//! A consumer, a local helper and its child. Trace the entire invocation.
use std::{
    env, io,
    process::{Command, ExitCode},
    time::{Duration, Instant},
};
#[cfg(target_os = "linux")]
use std::{fs, path::Path};
use zunder::{
    App, Outcome,
    process::*,
    update::{Client, Error, Notice, Product, Response, Transport},
};
use zunder_term::Reporter;

struct Fake(bool);
impl Transport for Fake {
    type Body = &'static [u8];
    fn get(&mut self, _: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
        assert!(self.0, "unexpected automatic lookup");
        Ok(Response::Ok {
            length: None,
            body: br#"{"tag_name":"v2.0.0"}"#,
        })
    }
    fn post(&mut self, _: &str, _: &[u8], _: Instant) -> Result<u16, Error> {
        panic!("offline URL hook dispatched")
    }
}

fn product() -> Product {
    Product::new("tools/sample", "sample", "host", "v").unwrap()
}
fn context(offline: bool) -> Notice {
    Notice {
        human: true,
        stdout_tty: true,
        stderr_tty: true,
        ci: false,
        opt_out: false,
        offline,
    }
}

#[derive(clap::Subcommand)]
enum Cli {
    Inspect {
        cache: std::path::PathBuf,
        mode: String,
    },
}

fn consumer() -> ExitCode {
    App::new(
        "sample",
        "1.0.0",
        |Cli::Inspect { cache, mode }, globals| {
            let exe = env::current_exe().unwrap();
            let product = product();
            let mut client = Client::new(&product, Fake(false));
            let timeout = Duration::from_secs(3);
            let mut hooks = [
                Hook {
                    event: "end",
                    authorized: true,
                    timeout,
                    delivery: Delivery::Url {
                        url: "https://service/secret",
                        client: &mut client,
                    },
                },
                Hook {
                    event: "end",
                    authorized: true,
                    timeout,
                    delivery: Delivery::Command(Program {
                        path: &exe,
                        args: &["forbidden".as_ref()],
                        allow_env: &[],
                    }),
                },
            ];
            let mut run = Run {
                tool: "sample",
                offline: true,
                lock: None,
                hooks: &mut hooks,
            };
            let now = if mode == "fail" { 100000 } else { 1 };
            Client::new(&product, Fake(false)).notice(
                &cache,
                now,
                context(run.offline),
                &"1.0.0".parse().unwrap(),
                io::stderr(),
            );
            let mut reporter = Reporter::new(io::stderr(), globals.into()).unwrap();
            run.execute(
                &mut reporter,
                || false,
                || {
                    let child = Program {
                        path: &exe,
                        args: &["helper".as_ref(), mode.as_ref()],
                        allow_env: &[],
                    }
                    .run(&[], Instant::now() + timeout, || false)
                    .unwrap();
                    assert!(child.status.success());
                    let outcome = if mode == "fail" {
                        Outcome::Error("local failure\n".into())
                    } else {
                        Outcome::Success(String::from_utf8(child.stdout).unwrap())
                    };
                    (
                        outcome,
                        Event {
                            name: "end",
                            fields: &[],
                            sensitive: &[],
                        },
                    )
                },
            )
            .unwrap()
        },
    )
    .run()
}

#[cfg(target_os = "linux")]
fn observe(exe: &Path, cache: &Path, mode: &str) {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new("strace")
        .env_clear()
        .args([
            "-ff",
            "-e",
            "trace=execve,socket,socketpair,io_uring_setup",
            "-e",
            "inject=socket:error=EACCES",
            "-e",
            "inject=socketpair:error=EACCES",
            "-o",
        ])
        .arg(dir.path().join("trace"))
        .arg("--")
        .arg(exe)
        .arg("inspect")
        .arg(cache)
        .arg(mode)
        .output()
        .expect("unverified without strace and descendant tracing");
    check_output(&output, mode);
    let mut attempts = Vec::new();
    let mut processes = 0;
    for file in fs::read_dir(dir.path()).unwrap() {
        let trace = fs::read_to_string(file.unwrap().path()).unwrap();
        assert!(
            trace.starts_with("execve(") && trace.lines().next().unwrap().ends_with("= 0"),
            "incomplete trace: {trace}"
        );
        assert!(
            trace
                .lines()
                .last()
                .unwrap()
                .starts_with("+++ exited with "),
            "missing exit: {trace}"
        );
        processes += 1;
        for line in trace.lines().skip(1) {
            if line.starts_with("socket(") || line.starts_with("socketpair(") {
                attempts.push(line.to_owned());
            } else {
                assert!(
                    line.starts_with("+++ exited with ") || line.starts_with("--- SIGCHLD "),
                    "unverified activity: {line}"
                );
            }
        }
    }
    assert_eq!(processes, 3, "missing consumer, helper or grandchild");
    if mode == "control" {
        assert_eq!(attempts.len(), 3, "{attempts:?}");
        assert!(
            attempts
                .iter()
                .all(|s| s.contains("EACCES") && s.contains("INJECTED"))
        );
        assert!(attempts.iter().any(|s| s.starts_with("socketpair(AF_UNIX")));
        assert!(attempts.iter().any(|s| s.starts_with("socket(AF_INET")));
        assert!(attempts.iter().any(|s| s.starts_with("socket(AF_UNIX")));
    } else {
        assert!(attempts.is_empty(), "offline socket attempts: {attempts:?}");
    }
}

fn check_output(output: &std::process::Output, mode: &str) {
    let fail = mode == "fail";
    assert_eq!(
        output.status.code(),
        Some(if fail { 2 } else { 0 }),
        "{output:?}"
    );
    assert_eq!(
        output.stdout,
        if fail { "" } else { "local result\n" }.as_bytes()
    );
    assert_eq!(
        output.stderr,
        if fail { "local failure\n" } else { "" }.as_bytes()
    );
}

fn main() -> ExitCode {
    let exe = env::current_exe().unwrap();
    let mode = env::args().nth(1);
    match mode.as_deref() {
        Some("inspect") => return consumer(),
        Some("forbidden") => panic!("offline command hook dispatched"),
        Some("helper") => {
            assert!(
                Command::new(exe)
                    .arg("leaf")
                    .arg(env::args().nth(2).unwrap())
                    .status()
                    .unwrap()
                    .success()
            );
        }
        Some("leaf") => {
            #[cfg(target_os = "linux")]
            if env::args().nth(2).as_deref() == Some("control") {
                let _ = std::net::UdpSocket::bind("127.0.0.1:0");
                let _ = std::os::unix::net::UnixDatagram::unbound();
                let _ = std::os::unix::net::UnixStream::pair();
            }
            println!("local result");
        }
        _ => {
            let cache = tempfile::tempdir().unwrap();
            let cache = cache.path();
            let mut notice = Vec::new();
            Client::new(&product(), Fake(true)).notice(
                cache,
                1,
                context(false),
                &"1.0.0".parse().unwrap(),
                &mut notice,
            );
            assert_eq!(notice, b"sample 2.0.0 is available\n");
            #[cfg(target_os = "linux")]
            if mode.as_deref() != Some("clean") {
                observe(&exe, cache, "control");
            }
            if mode.as_deref() != Some("control") {
                for mode in ["success", "fail"] {
                    #[cfg(target_os = "linux")]
                    observe(&exe, cache, mode);
                    #[cfg(not(target_os = "linux"))]
                    {
                        eprintln!("smoke only, socket observation unverified");
                        check_output(
                            &Command::new(&exe)
                                .arg("inspect")
                                .arg(cache)
                                .arg(mode)
                                .output()
                                .unwrap(),
                            mode,
                        );
                    }
                    #[cfg(unix)]
                    {
                        use zunder_testing::{Case, Observation};
                        let mut case = Case::new(
                            "sample",
                            mode,
                            if mode == "fail" {
                                Observation {
                                    status: 2,
                                    stderr: b"local failure\n".to_vec(),
                                    ..Default::default()
                                }
                            } else {
                                Observation {
                                    stdout: b"local result\n".to_vec(),
                                    ..Default::default()
                                }
                            },
                        );
                        case.args = vec![
                            "inspect".into(),
                            cache.to_str().unwrap().into(),
                            mode.into(),
                        ];
                        case.compare(&exe, &exe).unwrap();
                    }
                }
            }
        }
    }
    ExitCode::SUCCESS
}
