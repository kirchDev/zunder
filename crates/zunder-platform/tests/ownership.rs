use std::{
    env,
    fs::{self, File, TryLockError},
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use zunder_platform::OwnedChild;

fn until(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < end, "child did not reach expected state");
        thread::sleep(Duration::from_millis(5));
    }
}

fn main() {
    let exe = env::current_exe().unwrap();
    let mut args = env::args_os().skip(1);
    if let Some(role) = args.next().filter(|arg| {
        matches!(
            arg.to_str(),
            Some("leader" | "leaf" | "race" | "leave" | "fail" | "write" | "flood")
        )
    }) {
        if role == "write" || role == "flood" {
            use std::io::{self, Write};
            let mut out = io::stdout().lock();
            loop {
                out.write_all(&[b'o'; 128 * 1024]).unwrap();
                if role == "write" {
                    io::stderr().write_all(&[b'e'; 80 * 1024]).unwrap();
                    return;
                }
            }
        }
        let path = args.next().unwrap();
        let dir = Path::new(&path);
        if role == "leader" || role == "leave" {
            let mut leaf = Command::new(exe).arg("leaf").arg(dir).spawn().unwrap();
            if role == "leave" {
                until(|| dir.join("ready").exists());
                std::process::exit(23);
            }
            assert!(leaf.wait().unwrap().success());
        } else if role == "leaf" {
            let lock = File::create(dir.join("lock")).unwrap();
            lock.try_lock().unwrap();
            fs::write(dir.join("ready"), []).unwrap();
            until(|| dir.join("finish").exists());
            fs::write(dir.join("done"), []).unwrap();
        } else if role == "fail" {
            std::process::exit(17);
        } else {
            fs::write(dir.join("exiting"), []).unwrap();
        }
        return;
    }

    let run =
        |role: &str, dir: &Path| OwnedChild::spawn(Command::new(&exe).arg(role).arg(dir)).unwrap();
    let written = zunder_platform::collect(Command::new(&exe).arg("write"), 128 * 1024).unwrap();
    assert!(written.status.success());
    assert_eq!(written.stdout, vec![b'o'; 128 * 1024]);
    assert_eq!(written.stderr, vec![b'e'; 80 * 1024]);
    let overflow = zunder_platform::collect(Command::new(&exe).arg("flood"), 1024).unwrap();
    assert!(!overflow.status.success());
    assert!(overflow.stdout.len() > 1024);
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let first = run("leader", a.path());
    let mut second = run("leader", b.path());
    for dir in [&a, &b] {
        until(|| dir.path().join("ready").exists());
    }
    let probe = |dir: &Path| File::options().write(true).open(dir.join("lock")).unwrap();
    let lock = probe(a.path());
    assert!(matches!(lock.try_lock(), Err(TryLockError::WouldBlock)));
    first.finish().unwrap();
    until(|| lock.try_lock().is_ok());
    assert!(!a.path().join("done").exists());
    assert!(matches!(
        probe(b.path()).try_lock(),
        Err(TryLockError::WouldBlock)
    ));
    fs::write(b.path().join("finish"), []).unwrap();
    until(|| second.exited().unwrap());
    assert!(second.finish().unwrap().success());
    assert!(b.path().join("done").exists());

    let mut failed = run("fail", a.path());
    until(|| failed.exited().unwrap());
    assert_eq!(failed.finish().unwrap().code(), Some(17));

    let c = tempfile::tempdir().unwrap();
    let mut departed = run("leave", c.path());
    until(|| departed.exited().unwrap());
    let remaining = probe(c.path());
    assert!(matches!(
        remaining.try_lock(),
        Err(TryLockError::WouldBlock)
    ));
    assert_eq!(departed.finish().unwrap().code(), Some(23));
    until(|| remaining.try_lock().is_ok());
    assert!(!c.path().join("done").exists());

    assert!(OwnedChild::spawn(&mut Command::new(a.path().join("missing"))).is_err());
    for _ in 0..10 {
        let child = run("race", a.path());
        until(|| a.path().join("exiting").exists());
        child.finish().unwrap();
        fs::remove_file(a.path().join("exiting")).unwrap();
    }
    #[cfg(unix)]
    assert!(matches!(
        rustix::process::waitpid(None, rustix::process::WaitOptions::NOHANG),
        Err(rustix::io::Errno::CHILD)
    ));
}
