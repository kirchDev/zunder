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
        let product =
            Product::new("kirchDev/demo", "demo", "x86_64-unknown-linux-musl", "v").unwrap();
        let build = BuildIdentity::release("1.0.0", Some("1.0.0")).unwrap();
        let install = Installation::new(temp.path(), build, b"old").unwrap();
        let paths = Paths::new(&product, &install).unwrap();
        let pair = |bytes: &[u8]| Pair {
            binary: Data {
                bytes: bytes.to_vec(),
                mode: 0o755,
            },
            receipt: Some(Data {
                bytes: [b"receipt ", bytes].concat(),
                mode: 0o600,
            }),
        };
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
                fs::rename(from, to)?;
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
            assert!(
                matches!(name.to_str(), Some("demo" | ".demo.receipt" | ".demo.lock")),
                "{name:?}"
            );
        }
    }
}

#[test]
fn failure_before_and_after_each_move_restores_bytes_modes_and_absence() {
    for receipt in [false, true] {
        for at in 1..=5 {
            let f = Fixture::new(receipt);
            let result = f.publish(at, || Err(io::Error::other("move failed")));
            assert!(matches!(result, Err(Error::Io(_))));
            f.expect(&f.old);
        }
    }
}

#[test]
fn crash_recovery_is_explicit_locked_and_idempotent() {
    for receipt in [false, true] {
        for at in 1..=6 {
            let f = Fixture::new(receipt);
            assert!(
                catch_unwind(AssertUnwindSafe(|| f.publish(at, || panic!("interrupted")))).is_err()
            );
            let snapshot = f.paths.read().unwrap();
            assert_eq!(
                f.product.detect(&f.install, Ownership::Unmanaged).unwrap(),
                Kind::Interrupted
            );
            let lock = crate::exclusive(&f.paths.work.with_extension("lock")).unwrap();
            assert!(matches!(f.restart(), Err(Error::Busy)));
            assert!(f.paths.read().unwrap() == snapshot);
            drop(lock);
            if at == 6 {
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
    let result = f.publish(4, || {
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
        assert!(catch_unwind(AssertUnwindSafe(|| f.publish(4, || panic!("interrupted")))).is_err());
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
    DirBuilder::new().mode(0o700).create(&unrelated).unwrap();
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
