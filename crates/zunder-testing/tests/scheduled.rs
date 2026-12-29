use std::{env, fs, process::ExitCode, thread, time::Duration};
use zunder::{App, Outcome, process::*};
use zunder_term::Reporter;

#[derive(clap::Subcommand)]
enum Cli {
    Backup,
}

fn main() {
    if let Some(marker) = env::args_os().nth(1) {
        let file = fs::File::create(marker).unwrap();
        file.lock().unwrap();
        eprintln!("synthetic child secret");
        thread::sleep(Duration::from_secs(8));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let exe = env::current_exe().unwrap();
    let success = "{\"command\":\"backup\",\"data\":{},\"ok\":true,\"schemaVersion\":1}\n";
    for code in [2, 130, 0] {
        let marker = dir.path().join(format!("active-{code}"));
        let mut warnings = Vec::new();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let status = App::new("sample", "1.0.0", |Cli::Backup, globals| {
            let mut reporter = Reporter::new(&mut warnings, globals.into()).unwrap();
            Run {
                tool: "backup",
                offline: false,
                lock: Some(Target {
                    user_dir: dir.path(),
                    id: "same",
                }),
                hooks: &mut [Hook {
                    event: "finish",
                    authorized: true,
                    timeout: Duration::from_secs(1),
                    delivery: Delivery::Command(Program {
                        path: &exe,
                        args: &[marker.as_os_str()],
                        allow_env: &[],
                    }),
                }],
            }
            .execute(
                &mut reporter,
                || code == 130 && marker.exists(),
                || {
                    let result = match code {
                        2 => Outcome::Error("work failed\n".into()),
                        130 => Outcome::Abort("interrupted\n".into()),
                        _ => Outcome::Success(success.into()),
                    };
                    (
                        result,
                        Event {
                            name: "finish",
                            fields: &[("key", "sensitive-value")],
                            sensitive: &["sensitive-value"],
                        },
                    )
                },
            )
            .unwrap()
        })
        .run_from(["sample", "backup", "-vv", "--json"], &mut out, &mut err);
        assert_eq!(status, ExitCode::from(code));
        let expected = match code {
            2 => "work failed\n",
            130 => "interrupted\n",
            _ => "",
        };
        assert_eq!(err, expected.as_bytes());
        assert_eq!(out, if code == 0 { success } else { "" }.as_bytes());
        let warning = if code == 130 {
            "warn: command hook failed\n"
        } else {
            "warn: command hook timed out\n"
        };
        assert_eq!(warnings, warning.as_bytes());
        fs::File::open(marker)
            .unwrap()
            .try_lock()
            .expect("hook still active");
    }
}
