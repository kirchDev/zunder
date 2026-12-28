#![cfg(feature = "update")]
use clap::Subcommand;
use std::{io, process::ExitCode, time::Instant};
use zunder::{App, Builtin, Outcome, update::*};

#[derive(Subcommand)]
enum Commands {
    List,
}
struct NoNetwork;
impl Transport for NoNetwork {
    type Body = io::Empty;
    fn get(&mut self, _: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
        panic!("offline command attempted a lookup")
    }
}

#[test]
fn offline_facade_preserves_stdout_and_status_and_exposes_the_builtin() {
    let product = Product::new("kirchDev/demo", "demo", "x86_64-unknown-linux-musl", "v").unwrap();
    let mut notice = Vec::new();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let app = App::new("demo", "1.0.0", |_: Commands, globals| {
        let context = Notice {
            human: globals.format == "human",
            offline: true,
            ci: false,
            opt_out: false,
            stdout_tty: true,
            stderr_tty: true,
        };
        Client::new(&product, NoNetwork).notice(
            &std::env::temp_dir(),
            1,
            context,
            &"1.0.0".parse().unwrap(),
            &mut notice,
        );
        Outcome::Finding("list\n".into())
    })
    .builtin(Builtin::SelfUpdate, |_, _| panic!("wrong command"));
    let code = app.run_from(["demo", "list"], &mut out, &mut err);
    assert_eq!(code, ExitCode::from(1));
    assert_eq!(out, b"list\n");
    assert!(err.is_empty() && notice.is_empty());
}

#[test]
fn explicit_builtin_reports_a_failed_request_through_app() {
    struct Unavailable;
    impl Transport for Unavailable {
        type Body = io::Empty;
        fn get(&mut self, _: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
            Err(Error::Timeout)
        }
    }
    let product = Product::new("kirchDev/demo", "demo", "x86_64-unknown-linux-musl", "v").unwrap();
    let app = App::new("demo", "1.0.0", |_: Commands, _| panic!("wrong command")).builtin(
        Builtin::SelfUpdate,
        |_, _| {
            let error = Client::new(&product, Unavailable).latest().unwrap_err();
            Outcome::Error(format!("{error}\n"))
        },
    );
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(
        app.run_from(["demo", "self-update"], &mut out, &mut err),
        ExitCode::from(2)
    );
    assert_eq!(err, b"release request timed out\n");
    assert!(out.is_empty());
}
