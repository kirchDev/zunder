use std::{
    env, fs,
    io::{self, Write},
    process, thread,
    time::Duration,
};
use zunder_process::{Delivery, Event, Hook, Program, Run, StartError, Target};
use zunder_term::{ReportOptions, Reporter};

fn main() {
    let exe = env::current_exe().unwrap();
    let mut args = env::args_os().skip(1);
    let dir = tempfile::tempdir().unwrap();
    let path = args
        .next()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| dir.path().to_owned());
    let target = Target {
        user_dir: &path,
        id: "target",
    };
    let log = path.join("events");
    if let Some(mode) = args.next() {
        assert_eq!(args.next().unwrap(), "secret-argument");
        let body = serde_json::from_reader::<_, serde_json::Value>(io::stdin()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"schemaVersion":1,"tool":"backup","event":"done","fields":{"result":"ok","details":"[redacted]"}})
        );
        let mut reporter = Reporter::new(io::sink(), ReportOptions::default()).unwrap();
        let mut run = Run {
            tool: "backup",
            lock: Some(target),
            offline: false,
            hooks: &mut [],
        };
        if !matches!(
            run.execute(
                &mut reporter,
                || false,
                || -> ((), Event<'static>) { panic!() }
            ),
            Err(StartError::Busy)
        ) {
            process::exit(5);
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .unwrap();
        writeln!(file, "{}", mode.to_str().unwrap()).unwrap();
        eprintln!("synthetic-stderr");
        println!("synthetic-stdout");
        if mode == "slow" {
            thread::sleep(Duration::from_secs(3));
            writeln!(file, "late").unwrap();
        }
        if mode == "fail" {
            process::exit(3);
        }
        return;
    }
    for primary in [0, 2] {
        let missing = path.join("secret-missing");
        let modes = ["untrusted", "skip", "missing", "fail", "slow", "last"]
            .map(|mode| [path.as_os_str(), mode.as_ref(), "secret-argument".as_ref()]);
        let mut hooks: Vec<_> = modes
            .iter()
            .map(|args| Hook {
                event: if args[1] == "skip" { "other" } else { "done" },
                authorized: args[1] != "untrusted",
                timeout: Duration::from_millis(500),
                delivery: Delivery::Command(Program {
                    path: if args[1] == "missing" { &missing } else { &exe },
                    args,
                    allow_env: &[],
                }),
            })
            .collect();
        let mut warnings = Vec::new();
        let mut reporter = Reporter::new(
            &mut warnings,
            ReportOptions {
                verbose: 2,
                json: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut run = Run {
            tool: "backup",
            lock: Some(target),
            offline: false,
            hooks: &mut hooks,
        };
        let event = || Event {
            name: "done",
            fields: &[("details", "prefix-secret-value"), ("result", "ok")],
            sensitive: &["secret-value"],
        };
        let status = run
            .execute(&mut reporter, || false, || (primary, event()))
            .unwrap();
        assert_eq!(status, primary);
        assert_eq!(fs::read_to_string(&log).unwrap(), "fail\nslow\nlast\n");
        assert_eq!(
            String::from_utf8(warnings).unwrap(),
            "warn: command hook failed\nwarn: command hook failed\nwarn: command hook timed out\n"
        );
        fs::remove_file(&log).unwrap();
    }
}
