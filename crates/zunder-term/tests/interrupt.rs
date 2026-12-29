use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use zunder_term::{GroupEnd, InstallError, Interrupt, InterruptGuard, Interrupted};

fn isolated(name: &str, test: impl FnOnce()) {
    if std::env::var("ZUNDER_TERM_TEST").as_deref() == Ok(name) {
        test();
        return;
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("ZUNDER_TERM_TEST", name)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn failed_setup_and_teardown_release_exclusive_ownership() {
    isolated(
        "failed_setup_and_teardown_release_exclusive_ownership",
        || {
            assert!(matches!(
                InterruptGuard::install(|_| Err::<(), _>("unavailable")),
                Err(InstallError::Setup("unavailable"))
            ));
            let guard = InterruptGuard::install(|_| Ok::<_, ()>(())).unwrap();
            thread::spawn(|| {
                assert!(matches!(
                    InterruptGuard::install(|_| -> Result<(), ()> { panic!("setup while busy") }),
                    Err(InstallError::Busy)
                ));
            })
            .join()
            .unwrap();
            drop(guard);
            let next = InterruptGuard::install(|_| Ok::<_, ()>(())).unwrap();
            assert!(next.finish().is_ok());
        },
    );
}

#[test]
fn interrupts_are_scoped_to_the_owner_even_during_unsubscribe() {
    isolated(
        "interrupts_are_scoped_to_the_owner_even_during_unsubscribe",
        || {
            struct Subscription(Interrupt);
            impl Drop for Subscription {
                fn drop(&mut self) {
                    assert!(matches!(
                        InterruptGuard::install(|_| Ok::<_, ()>(())),
                        Err(InstallError::Busy)
                    ));
                    self.0.trigger();
                }
            }
            let mut old = None;
            let guard = InterruptGuard::install(|signal| {
                old = Some(signal.clone());
                Ok::<_, ()>(Subscription(signal))
            })
            .unwrap();
            assert_eq!(guard.finish(), Err(Interrupted));
            let next = InterruptGuard::install(|_| Ok::<_, ()>(())).unwrap();
            old.unwrap().trigger();
            assert!(next.finish().is_ok());
        },
    );
}

#[derive(Clone, Default)]
struct GroupDouble {
    ended: Arc<Mutex<Vec<GroupEnd>>>,
}

impl GroupDouble {
    fn cleanup(&self) -> impl FnOnce(GroupEnd) + Send + 'static {
        let group = self.clone();
        move |reason| group.ended.lock().unwrap().push(reason)
    }

    fn ends(&self) -> Vec<GroupEnd> {
        self.ended.lock().unwrap().clone()
    }
}

#[test]
fn interrupt_reaches_only_live_owned_groups_once() {
    isolated("interrupt_reaches_only_live_owned_groups_once", || {
        let mut event = None;
        let guard = InterruptGuard::install(|signal| {
            event = Some(signal);
            Ok::<_, ()>(())
        })
        .unwrap();
        let event = event.unwrap();
        let [a, b, exited, late] = std::array::from_fn(|_| GroupDouble::default());
        let first = guard.register(a.cleanup());
        let second = guard.register(b.cleanup());
        drop(guard.register(exited.cleanup()));
        event.trigger();
        event.trigger();
        assert_eq!(a.ends(), [GroupEnd::Interrupted]);
        assert_eq!(b.ends(), [GroupEnd::Interrupted]);
        drop(guard.register(late.cleanup()));
        drop((first, second));
        assert_eq!(guard.finish(), Err(Interrupted));
        for group in [a, b, late] {
            assert_eq!(group.ends(), [GroupEnd::Interrupted]);
        }
        assert_eq!(exited.ends(), [GroupEnd::Exited]);
    });
}

#[test]
fn request_cancellation_leaves_the_process_and_other_requests_running() {
    isolated(
        "request_cancellation_leaves_the_process_and_other_requests_running",
        || {
            let guard = InterruptGuard::install(|_| Ok::<_, ()>(())).unwrap();
            let a = GroupDouble::default();
            let b = GroupDouble::default();
            let live = guard.register(b.cleanup());
            guard.register(a.cleanup()).cancel();
            assert_eq!(a.ends(), [GroupEnd::Cancelled]);
            assert!(b.ends().is_empty());
            drop(live);
            assert_eq!(b.ends(), [GroupEnd::Exited]);
            assert!(guard.finish().is_ok());
        },
    );
}

#[test]
fn exit_racing_interrupt_cleans_up_once_and_reports_abort() {
    isolated(
        "exit_racing_interrupt_cleans_up_once_and_reports_abort",
        || {
            for _ in 0..32 {
                let mut event = None;
                let guard = InterruptGuard::install(|signal| {
                    event = Some(signal);
                    Ok::<_, ()>(())
                })
                .unwrap();
                let child = GroupDouble::default();
                let group = guard.register(child.cleanup());
                let start = std::sync::Barrier::new(2);
                thread::scope(|scope| {
                    scope.spawn(|| {
                        start.wait();
                        event.unwrap().trigger();
                    });
                    start.wait();
                    drop(group);
                });
                assert!(matches!(
                    child.ends().as_slice(),
                    [GroupEnd::Exited | GroupEnd::Interrupted]
                ));
                assert!(guard.interrupted());
                assert_eq!(guard.finish(), Err(Interrupted));
            }
        },
    );
}

#[test]
fn cleanup_reaps_owned_workers_and_leaves_an_unrelated_worker_alive() {
    const NAME: &str = "cleanup_reaps_owned_workers_and_leaves_an_unrelated_worker_alive";
    if std::env::var_os("ZUNDER_TERM_PIPE_WORKER").is_some() {
        std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
        return;
    }
    isolated(NAME, || {
        let spawn = || {
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAME])
                .env("ZUNDER_TERM_PIPE_WORKER", "1")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap()
        };
        let mut unrelated = spawn();
        let mut owned = [spawn(), spawn()];
        let mut event = None;
        let guard = InterruptGuard::install(|signal| {
            event = Some(signal);
            Ok::<_, ()>(())
        })
        .unwrap();
        let (sent, received) = std::sync::mpsc::channel();
        let group = guard.register(move |reason| {
            assert_eq!(reason, GroupEnd::Interrupted);
            // The process double closes the pipes and waits in place of OS group teardown.
            for worker in &mut owned {
                assert!(worker.wait().unwrap().success());
            }
            sent.send(()).unwrap();
        });
        event.unwrap().trigger();
        received.try_recv().unwrap();
        assert!(unrelated.try_wait().unwrap().is_none());
        assert!(unrelated.wait().unwrap().success());
        drop(group);
        assert_eq!(guard.finish(), Err(Interrupted));
    });
}
