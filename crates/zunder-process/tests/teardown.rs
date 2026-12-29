use std::{
    env, fs,
    process::{self, Command},
    thread,
    time::{Duration, Instant},
};
use zunder_process::{Failure, Program};
use zunder_term::InterruptGuard;

fn main() {
    let exe = env::current_exe().unwrap();
    let mut args = env::args_os().skip(1);
    if let Some(mode) = args.next() {
        if mode == "fail" {
            process::exit(7);
        }
        let dir = std::path::PathBuf::from(args.next().unwrap());
        if mode == "race" {
            fs::write(dir.join("exiting"), []).unwrap();
            return;
        }
        if mode == "leaf" {
            fs::write(dir.join("ready"), b"").unwrap();
            thread::sleep(Duration::from_millis(850));
            fs::write(dir.join("survived"), b"").unwrap();
        } else {
            #[expect(
                clippy::zombie_processes,
                reason = "the leader must exit while the descendant holds both pipes"
            )]
            let _leaf = Command::new(exe).arg("leaf").arg(dir).spawn().unwrap();
        }
        return;
    }
    let fail = Program {
        path: &exe,
        args: &["fail".as_ref()],
        allow_env: &[],
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    assert_eq!(
        fail.run(&[], deadline, || false).unwrap().status.code(),
        Some(7)
    );
    assert!(matches!(
        Program {
            path: &exe.with_file_name("absent-program"),
            ..fail
        }
        .run(&[], deadline, || false),
        Err(Failure::Spawn(_))
    ));
    for _ in 0..10 {
        let dir = tempfile::tempdir().unwrap();
        let race = Program {
            path: &exe,
            args: &["race".as_ref(), dir.path().as_os_str()],
            allow_env: &[],
        };
        let result = race.run(&[], Instant::now() + Duration::from_secs(3), || {
            dir.path().join("exiting").exists()
        });
        assert!(dir.path().join("exiting").exists());
        match result {
            Ok(output) => assert!(output.status.success()),
            Err(Failure::Cancelled) => (),
            other => panic!("unexpected exit race: {other:?}"),
        }
        #[cfg(unix)]
        assert!(matches!(
            rustix::process::waitpid(None, rustix::process::WaitOptions::NOHANG),
            Err(rustix::io::Errno::CHILD)
        ));
    }
    let invalid = Program {
        allow_env: &["BAD=KEY"],
        ..fail
    };
    assert!(matches!(
        invalid.run(&[], Instant::now() + Duration::from_secs(1), || false),
        Err(Failure::Setup(_))
    ));
    let other = tempfile::tempdir().unwrap();
    let mut unrelated = Command::new(&exe)
        .arg("leaf")
        .arg(other.path())
        .spawn()
        .unwrap();
    let timeout = tempfile::tempdir().unwrap();
    let interrupt = tempfile::tempdir().unwrap();
    let mut signal = None;
    let guard = InterruptGuard::install(|s| {
        signal = Some(s);
        Ok::<_, ()>(())
    })
    .unwrap();
    for dir in [&timeout, &interrupt] {
        let start = Instant::now();
        let program = Program {
            path: &exe,
            args: &["parent".as_ref(), dir.path().as_os_str()],
            allow_env: &[],
        };
        let ready = dir.path().join("ready");
        let result = program.run(&[], start + Duration::from_millis(500), || {
            if dir.path() == interrupt.path() && ready.exists() {
                signal.as_ref().unwrap().trigger();
            }
            guard.interrupted()
        });
        assert!(ready.exists());
        if dir.path() == timeout.path() {
            assert!(matches!(result, Err(Failure::Timeout)), "{result:?}");
        } else {
            assert!(matches!(result, Err(Failure::Cancelled)), "{result:?}");
        }
        assert!(start.elapsed() < Duration::from_millis(800));
    }
    assert!(guard.finish().is_err());
    assert!(unrelated.wait().unwrap().success());
    assert!(other.path().join("survived").exists());
    thread::sleep(Duration::from_millis(900));
    for dir in [timeout, interrupt] {
        assert!(!dir.path().join("survived").exists());
    }
}
