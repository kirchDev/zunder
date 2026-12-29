#![forbid(unsafe_code)]

#[cfg(not(unix))]
fn main() {
    eprintln!("redaction requires the Unix conformance harness");
}

// Reuse the conformance harness's bounded capture without exposing a new API.
// Mcp::check expects a successful tool call and consumes the transcript.
#[cfg(unix)]
#[path = "../../src/process.rs"]
mod process;
#[cfg(unix)]
use zunder_testing::{Fault, Observation};
#[cfg(unix)]
mod sample;
#[cfg(unix)]
mod scan;
#[cfg(unix)]
mod suite;

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    use std::{env, process::ExitCode, thread};
    match env::args().nth(1).as_deref() {
        Some("hook") => return sample::capture("hook", sample::hook),
        Some("inspect") => return sample::capture("child", sample::cli),
        Some("mcp") => sample::serve(),
        _ => {
            scan::controls();
            let cases = ["human", "json", "mcp"];
            if env::args().any(|arg| arg == "--test-threads=1") {
                cases.into_iter().for_each(suite::run);
            } else {
                thread::scope(|scope| {
                    for case in cases {
                        scope.spawn(move || suite::run(case));
                    }
                });
            }
        }
    }
    ExitCode::SUCCESS
}
