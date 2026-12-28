use std::{cell::Cell, io::Cursor, time::Instant};
use zunder_update::*;

struct Lookup<'a>(&'a Cell<u32>, Option<Error>);
impl Transport for Lookup<'_> {
    type Body = Cursor<Vec<u8>>;
    fn get(&mut self, _: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
        self.0.set(self.0.get() + 1);
        if let Some(e) = self.1.take() {
            return Err(e);
        }
        Ok(Response::Ok {
            length: None,
            body: Cursor::new(br#"{"tag_name":"v2.0.0"}"#.to_vec()),
        })
    }
}
const HUMAN: Notice = Notice {
    human: true,
    stdout_tty: true,
    stderr_tty: true,
    ci: false,
    offline: false,
    opt_out: false,
};
fn product() -> Product {
    Product::new("kirchDev/demo", "demo", "x86_64-unknown-linux-musl", "v").unwrap()
}
#[test]
fn suppressed_calls_skip_even_cached_notices_and_attempts_reserve_a_day() {
    let cache = tempfile::tempdir().unwrap();
    let p = product();
    let count = Cell::new(0);
    let invoke = |now, context, error, version: &str| {
        let mut err = Vec::new();
        let current = version.parse().unwrap();
        Client::new(&p, Lookup(&count, error)).notice(
            cache.path(),
            now,
            context,
            &current,
            &mut err,
        );
        String::from_utf8(err).unwrap()
    };
    let silent = || {
        for context in [
            Notice {
                human: false,
                ..HUMAN
            },
            Notice {
                stdout_tty: false,
                ..HUMAN
            },
            Notice {
                stderr_tty: false,
                ..HUMAN
            },
            Notice { ci: true, ..HUMAN },
            Notice {
                offline: true,
                ..HUMAN
            },
            Notice {
                opt_out: true,
                ..HUMAN
            },
        ] {
            assert!(invoke(20, context, None, "1.0.0").is_empty());
        }
    };
    silent();
    assert_eq!(count.get(), 0);
    assert!(invoke(10, HUMAN, Some(Error::NotStarted), "1.0.0").is_empty());
    assert_eq!(p.last_check(cache.path()).unwrap().attempt, None);
    assert!(invoke(11, HUMAN, None, "1.0.0").contains("2.0.0"));
    silent();
    assert!(invoke(21, HUMAN, None, "2.0.0").is_empty());
    assert!(invoke(86410, HUMAN, None, "1.0.0").contains("2.0.0"));
    assert_eq!(count.get(), 2);
    assert!(invoke(86411, HUMAN, Some(Error::Timeout), "1.0.0").is_empty());
    assert!(invoke(172810, HUMAN, None, "1.0.0").is_empty());
    assert_eq!(count.get(), 3);
    let check = p.last_check(cache.path()).unwrap();
    assert_eq!(check.attempt, Some(86411));
    assert_eq!(check.last_valid, Some((11, "2.0.0".parse().unwrap())));
    assert!(invoke(172811, HUMAN, None, "1.0.0").contains("2.0.0"));
    assert_eq!(count.get(), 4);
}

#[test]
fn overlapping_and_interrupted_lookups_leave_a_complete_reservation() {
    struct Interrupted<'a>(&'a Product, &'a std::path::Path);
    impl Transport for Interrupted<'_> {
        type Body = std::io::Empty;
        fn get(&mut self, _: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
            assert_eq!(self.0.last_check(self.1).unwrap().attempt, Some(86401));
            let count = Cell::new(0);
            let mut err = Vec::new();
            Client::new(self.0, Lookup(&count, None)).notice(
                self.1,
                86401,
                HUMAN,
                &"1.0.0".parse().unwrap(),
                &mut err,
            );
            assert_eq!(count.get(), 0);
            assert!(err.is_empty());
            panic!("simulated interruption")
        }
    }
    let p = product();
    let cache = tempfile::tempdir().unwrap();
    let path = cache.path();
    let current = "1.0.0".parse().unwrap();
    let count = Cell::new(0);
    let mut client = Client::new(&p, Lookup(&count, None));
    client.notice(path, 1, HUMAN, &current, std::io::sink());
    assert!(
        std::panic::catch_unwind(|| {
            Client::new(&p, Interrupted(&p, path)).notice(
                path,
                86401,
                HUMAN,
                &current,
                std::io::sink(),
            )
        })
        .is_err()
    );
    let state = p.last_check(path).unwrap();
    assert_eq!(state.attempt, Some(86401));
    assert_eq!(state.last_valid, Some((1, "2.0.0".parse().unwrap())));
    client.notice(path, 86402, HUMAN, &current, std::io::sink());
    assert_eq!(count.get(), 1);
    assert_eq!(client.latest().unwrap().to_string(), "2.0.0");
    assert_eq!(count.get(), 2);
}

#[test]
fn a_deadline_elapsed_before_dispatch_does_not_consume_the_interval() {
    struct Clock(Cell<std::time::Instant>);
    impl Transport for Clock {
        type Body = std::io::Empty;
        fn now(&self) -> Instant {
            let time = self.0.get();
            self.0.set(time + std::time::Duration::from_secs(8));
            time
        }
        fn get(&mut self, _: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
            panic!("late start")
        }
    }
    let p = product();
    let cache = tempfile::tempdir().unwrap();
    Client::new(&p, Clock(Cell::new(Instant::now()))).notice(
        cache.path(),
        1,
        HUMAN,
        &"1.0.0".parse().unwrap(),
        std::io::sink(),
    );
    assert_eq!(p.last_check(cache.path()).unwrap().attempt, None);
}
