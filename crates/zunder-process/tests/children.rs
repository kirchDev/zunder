use std::{
    env,
    io::{self, Read},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use zunder_process::Program;

fn main() {
    let exe = env::current_exe().unwrap();
    match env::args().nth(1).as_deref() {
        None => {
            assert!(
                Command::new(exe)
                    .arg("parent")
                    .env("PERMITTED", "present")
                    .env("DENIED", "synthetic-credential")
                    .env_remove("MISSING")
                    .status()
                    .unwrap()
                    .success()
            );
        }
        Some("parent") => {
            thread::scope(|s| {
                for allowed in [true, false] {
                    let exe = &exe;
                    s.spawn(move || {
                        let output = Program {
                            path: exe,
                            args: &["child".as_ref(), "$PERMITTED; *".as_ref()],
                            allow_env: if allowed {
                                &["PERMITTED", "MISSING"]
                            } else {
                                &[]
                            },
                        }
                        .run(b"payload", Instant::now() + Duration::from_secs(3), || {
                            false
                        })
                        .unwrap();
                        assert!(output.status.success());
                        assert_eq!(
                            output.stdout,
                            if allowed { "present" } else { "absent" }.as_bytes()
                        );
                    });
                }
            });
            assert_eq!(env::var("DENIED").unwrap(), "synthetic-credential");
        }
        Some("child") => {
            assert_eq!(env::args().nth(2).unwrap(), "$PERMITTED; *");
            assert!(env::var_os("DENIED").is_none() && env::var_os("MISSING").is_none());
            let mut input = String::new();
            io::stdin().read_to_string(&mut input).unwrap();
            assert_eq!(input, "payload");
            print!("{}", env::var("PERMITTED").unwrap_or("absent".into()));
        }
        _ => unreachable!(),
    }
}
