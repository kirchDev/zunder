use super::*;
use crate::{BuildIdentity, Client, Installation, Kind, Ownership, Response, Transport};
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};

struct Offline;
impl Transport for Offline {
    type Body = io::Empty;
    fn get(&mut self, _: &str, _: std::time::Instant) -> Result<Response<Self::Body>, Error> {
        panic!("no request before recovery")
    }
}

fn entry_is_installation_file(paths: &Paths, name: &std::ffi::OsStr) -> bool {
    let path = paths.dir.join(name);
    path == paths.binary || path == paths.receipt || path == paths.work.with_extension("lock")
}

const COMMIT: usize = if cfg!(windows) { 8 } else { 6 };

fn product() -> Product {
    Product::new(
        "kirchDev/demo",
        "demo",
        if cfg!(windows) {
            "x86_64-pc-windows-msvc"
        } else {
            "x86_64-unknown-linux-musl"
        },
        "v",
    )
    .unwrap()
}

fn pair(bytes: &[u8]) -> Pair {
    Pair {
        binary: Data {
            bytes: bytes.to_vec(),
            mode: 0o755,
        },
        receipt: Some(Data {
            bytes: [b"receipt ", bytes].concat(),
            mode: 0o600,
        }),
    }
}

struct Fixture {
    _temp: tempfile::TempDir,
    product: Product,
    install: Installation,
    paths: Paths,
    old: Pair,
    new: Pair,
}

impl Fixture {
    fn new(receipt: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let product = product();
        let build = BuildIdentity::release("1.0.0", Some("1.0.0")).unwrap();
        let install = Installation::new(temp.path(), build, b"old").unwrap();
        let paths = Paths::new(&product, &install).unwrap();
        let mut old = pair(b"old");
        if !receipt {
            old.receipt = None
        }
        old.binary.save(&paths.binary).unwrap();
        if let Some(data) = &old.receipt {
            data.save(&paths.receipt).unwrap()
        }
        Self {
            _temp: temp,
            product,
            install,
            paths,
            old,
            new: pair(b"new"),
        }
    }
    fn publish(
        &self,
        at: usize,
        mut interrupt: impl FnMut() -> io::Result<()>,
    ) -> Result<Update, Error> {
        let mut step = 0;
        self.paths.publish(
            &self.product,
            &self.old,
            &self.new,
            || Ok(()),
            |from, to| {
                step += 1;
                if step == at {
                    interrupt()?
                }
                self.paths.move_entry(from, to)?;
                step += 1;
                if step == at {
                    interrupt()?
                }
                Ok(())
            },
        )
    }
    fn restart(&self) -> Result<Update, Error> {
        Client::new(&self.product, Offline).self_update(&self.install, "", || Ownership::Unmanaged)
    }
    fn expect(&self, pair: &Pair) {
        assert!(self.paths.read().unwrap() == *pair);
        for entry in fs::read_dir(&self.paths.dir).unwrap() {
            let name = entry.unwrap().file_name();
            assert!(entry_is_installation_file(&self.paths, &name), "{name:?}");
        }
    }
}

#[test]
fn failure_before_and_after_each_move_restores_bytes_modes_and_absence() {
    for receipt in [false, true] {
        for at in 1..COMMIT {
            let f = Fixture::new(receipt);
            let result = f.publish(at, || Err(io::Error::other("move failed")));
            if at == 1 {
                assert!(matches!(result, Err(Error::Io(_))));
            } else {
                assert!(matches!(result, Err(Error::RolledBack(_))));
            }
            f.expect(&f.old);
        }
    }
}

#[test]
fn crash_recovery_is_explicit_locked_and_idempotent() {
    for receipt in [false, true] {
        for at in 1..=COMMIT {
            let f = Fixture::new(receipt);
            assert!(
                catch_unwind(AssertUnwindSafe(|| f.publish(at, || panic!("interrupted")))).is_err()
            );
            let snapshot = (
                fs::read(&f.paths.binary).ok(),
                fs::read(&f.paths.receipt).ok(),
            );
            let expected = if at == 1 {
                Some(b"old".as_slice())
            } else if cfg!(windows) && at < 4 {
                None
            } else {
                Some(b"new".as_slice())
            };
            assert_eq!(snapshot.0.as_deref(), expected);
            assert_eq!(
                f.product.detect(&f.install, Ownership::Unmanaged).unwrap(),
                Kind::Interrupted
            );
            let lock = crate::try_exclusive(
                access::open_lock(&f.paths.work.with_extension("lock")).unwrap(),
            )
            .unwrap();
            assert!(matches!(f.restart(), Err(Error::Busy)));
            assert_eq!(
                (
                    fs::read(&f.paths.binary).ok(),
                    fs::read(&f.paths.receipt).ok()
                ),
                snapshot
            );
            // A concurrent fork can retain a copy until it execs.
            let _inherited = lock.try_clone().unwrap();
            lock.unlock().unwrap();
            if at == COMMIT {
                assert_eq!(f.restart().unwrap(), Update::Completed);
                f.expect(&f.new);
            } else {
                assert_eq!(f.restart().unwrap(), Update::Restored);
                f.expect(&f.old);
            }
            assert!(f.paths.recover(&f.product).unwrap().is_none());
        }
    }
}

#[test]
fn failed_restoration_retains_material_and_can_be_retried() {
    let f = Fixture::new(true);
    let obstacle = f.paths.work.join("restore");
    let result = f.publish(COMMIT - 2, || {
        fs::create_dir(&obstacle)?;
        Err(io::Error::other("receipt sync failed"))
    });
    assert!(matches!(result, Err(Error::RepairRequired(_))));
    assert!(f.paths.work.join("prior").exists());
    fs::remove_dir(obstacle).unwrap();
    assert_eq!(f.restart().unwrap(), Update::Restored);
    f.expect(&f.old);
}

#[test]
fn uncertain_evidence_is_never_overwritten_or_discarded() {
    for damaged in ["journal", "prior", "receipt", "live"] {
        let f = Fixture::new(true);
        assert!(
            catch_unwind(AssertUnwindSafe(
                || f.publish(COMMIT - 2, || panic!("interrupted"))
            ))
            .is_err()
        );
        let target = if damaged == "live" {
            f.paths.binary.clone()
        } else {
            f.paths.work.join(damaged)
        };
        fs::write(&target, b"unrelated").unwrap();
        assert!(matches!(f.restart(), Err(Error::RepairRequired(_))));
        assert_eq!(fs::read(target).unwrap(), b"unrelated");
        assert!(f.paths.work.exists());
    }
}

#[test]
fn an_unidentified_directory_is_not_disposable_staging() {
    let f = Fixture::new(true);
    let unrelated = f.paths.work.with_extension("preparing");
    access::create_private(&unrelated).unwrap();
    fs::write(unrelated.join("prior"), b"unrelated").unwrap();
    assert!(matches!(f.restart(), Err(Error::RepairRequired(_))));
    assert_eq!(fs::read(unrelated.join("prior")).unwrap(), b"unrelated");
}

#[test]
fn a_changed_pair_at_the_last_check_is_left_alone_without_an_active_journal() {
    let f = Fixture::new(true);
    let result = f.paths.publish(
        &f.product,
        &f.old,
        &f.new,
        || {
            fs::write(&f.paths.binary, b"intervening install")?;
            Err(Error::Ownership)
        },
        |_, _| panic!("rejected before replacement"),
    );
    assert!(matches!(result, Err(Error::Ownership)));
    assert_eq!(fs::read(&f.paths.binary).unwrap(), b"intervening install");
    assert!(!f.paths.work.exists());
    assert!(!f.paths.work.with_extension("preparing").exists());
}

#[cfg(windows)]
#[test]
fn interruption_in_the_launch_gap_requires_the_explicit_locked_update() {
    let f = Fixture::new(true);
    assert!(
        catch_unwind(AssertUnwindSafe(|| f.publish(2, || {
            assert!(!f.paths.binary.exists());
            assert!(f.paths.work.join("running").is_file());
            assert!(f.paths.work.join("journal").is_file());
            panic!("lost power")
        })))
        .is_err()
    );
    assert_eq!(
        f.product.detect(&f.install, Ownership::Unmanaged).unwrap(),
        Kind::Interrupted
    );
    assert!(!f.paths.binary.exists());
    assert_eq!(f.restart().unwrap(), Update::Restored);
    f.expect(&f.old);
}

#[cfg(windows)]
#[test]
fn a_competing_entry_survives_publication_and_recovery() {
    let f = Fixture::new(true);
    let result = f.publish(2, || fs::write(&f.paths.binary, b"unrelated"));
    assert!(matches!(result, Err(Error::RepairRequired(_))));
    assert!(matches!(f.restart(), Err(Error::RepairRequired(_))));
    assert_eq!(fs::read(&f.paths.binary).unwrap(), b"unrelated");
    assert_eq!(fs::read(f.paths.work.join("running")).unwrap(), b"old");
    assert!(f.paths.work.join("journal").is_file());
}

#[test]
fn a_second_writer_cannot_follow_a_shared_lock_file() {
    let f = Fixture::new(true);
    let unrelated = f.paths.dir.join("unrelated");
    fs::write(&unrelated, b"unrelated").unwrap();
    fs::hard_link(&unrelated, f.paths.work.with_extension("lock")).unwrap();
    assert!(matches!(f.restart(), Err(Error::Untrusted)));
    assert_eq!(fs::read(unrelated).unwrap(), b"unrelated");
    assert!(f.paths.read().unwrap() == f.old);
}

#[test]
fn exiting_after_the_first_move_releases_the_lock_for_recovery() {
    use std::{env, process};
    const KEY: &str = "ZUNDER_TEST_CRASH_DIR";
    if let Some(dir) = env::var_os(KEY) {
        let product = product();
        let build = BuildIdentity::release("1.0.0", Some("1.0.0")).unwrap();
        let install = Installation::new(Path::new(&dir), build, b"old").unwrap();
        let paths = Paths::new(&product, &install).unwrap();
        let _lock =
            crate::try_exclusive(access::open_lock(&paths.work.with_extension("lock")).unwrap())
                .unwrap();
        assert!(paths.read().unwrap() == pair(b"old"));
        paths
            .publish(
                &product,
                &pair(b"old"),
                &pair(b"new"),
                || Ok(()),
                |from, to| {
                    paths.move_entry(from, to)?;
                    process::exit(42);
                },
            )
            .unwrap();
        unreachable!();
    }
    let f = Fixture::new(true);
    let status = process::Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "transaction::tests::exiting_after_the_first_move_releases_the_lock_for_recovery",
        ])
        .env(KEY, &f.paths.dir)
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(42));
    assert_eq!(
        f.product.detect(&f.install, Ownership::Unmanaged).unwrap(),
        Kind::Interrupted
    );
    assert_eq!(f.paths.binary.exists(), cfg!(unix));
    assert_eq!(f.restart().unwrap(), Update::Restored);
    f.expect(&f.old);
}
