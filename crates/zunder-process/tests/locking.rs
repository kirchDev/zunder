use std::{
    env, fs, io,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use zunder_process::{Event, Run, StartError, Target};
use zunder_term::{ReportOptions, Reporter};

fn main() {
    let mut args = env::args_os().skip(1);
    let mut reporter = Reporter::new(io::sink(), ReportOptions::default()).unwrap();
    let event = || Event {
        name: "finished",
        fields: &[],
        sensitive: &[],
    };
    if let Some(dir) = args.next() {
        let dir = Path::new(&dir);
        Run {
            tool: "backup",
            lock: Some(Target {
                user_dir: dir,
                id: "bucket",
            }),
            offline: false,
            hooks: &mut [],
        }
        .execute(
            &mut reporter,
            || false,
            || {
                fs::write(dir.join("entered"), []).unwrap();
                thread::sleep(Duration::from_secs(10));
                ((), event())
            },
        )
        .unwrap();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    #[cfg(unix)]
    replaced_lock_is_not_ownership();
    let mut owner = Command::new(env::current_exe().unwrap())
        .arg(path)
        .spawn()
        .unwrap();
    let started = Instant::now();
    while !path.join("entered").exists() {
        assert!(started.elapsed() < Duration::from_secs(3));
        thread::sleep(Duration::from_millis(5));
    }
    let target = Target {
        user_dir: path,
        id: "bucket",
    };
    let mut run = Run {
        tool: "backup",
        lock: Some(target),
        offline: false,
        hooks: &mut [],
    };
    for _ in 0..2 {
        let start = Instant::now();
        assert!(matches!(
            run.execute(
                &mut reporter,
                || false,
                || -> ((), Event<'static>) { panic!("busy work") }
            ),
            Err(StartError::Busy)
        ));
        assert!(start.elapsed() < Duration::from_secs(1));
    }
    for (tool, lock) in [
        ("backup", None),
        ("other", Some(target)),
        (
            "backup",
            Some(Target {
                id: "different",
                ..target
            }),
        ),
    ] {
        Run {
            tool,
            lock,
            offline: false,
            hooks: &mut [],
        }
        .execute(&mut reporter, || false, || ((), event()))
        .unwrap();
    }
    owner.kill().unwrap();
    owner.wait().unwrap();
    for code in [2, 130, 0, 0] {
        assert_eq!(
            run.execute(&mut reporter, || false, || (code, event()))
                .unwrap(),
            code
        );
    }
    let invalid = path.join("entered");
    run.lock = Some(Target {
        user_dir: &invalid,
        ..target
    });
    assert!(matches!(
        run.execute(
            &mut reporter,
            || false,
            || -> ((), Event<'static>) { panic!("unowned work") }
        ),
        Err(StartError::Lock(_))
    ));
}

#[cfg(unix)]
fn replaced_lock_is_not_ownership() {
    let dir = tempfile::tempdir().unwrap();
    let mut reporter = Reporter::new(io::sink(), Default::default()).unwrap();
    let mut run = Run {
        tool: "backup",
        lock: Some(Target {
            user_dir: dir.path(),
            id: "example",
        }),
        offline: false,
        hooks: &mut [],
    };
    run.execute(
        &mut reporter,
        || false,
        || {
            (
                (),
                Event {
                    name: "done",
                    fields: &[],
                    sensitive: &[],
                },
            )
        },
    )
    .unwrap();
    let name = fs::read_dir(dir.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let original = dir.path().join("original");
    fs::rename(&name, &original).unwrap();
    std::os::unix::fs::symlink(original, name).unwrap();
    assert!(matches!(
        run.execute(
            &mut reporter,
            || false,
            || -> ((), Event<'static>) { panic!("followed a symlink") }
        ),
        Err(StartError::Lock(_))
    ));
}
