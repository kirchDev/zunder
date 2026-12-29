#![cfg(feature = "https")]

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};
use zunder_process::{Delivery, Event, Hook, Run};
use zunder_term::{ReportOptions, Reporter};
use zunder_update::{Client, Error, Product, Response, Transport};

struct Fake {
    calls: Rc<RefCell<Vec<String>>>,
    at: Instant,
}

impl Transport for Fake {
    type Body = &'static [u8];
    fn get(&mut self, _: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
        panic!()
    }
    fn now(&self) -> Instant {
        self.at
    }
    fn post(&mut self, url: &str, json: &[u8], deadline: Instant) -> Result<u16, Error> {
        assert!(deadline > self.at && deadline <= Instant::now() + Duration::from_secs(2));
        let body: serde_json::Value = serde_json::from_slice(json).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"event":"end","schemaVersion":1,"tool":"sync","fields":{"name":"[redacted]"}})
        );
        self.calls.borrow_mut().push(url.to_owned());
        match url {
            "https://service/fail" => Ok(503),
            "https://service/slow" => {
                self.at = deadline;
                Ok(200)
            }
            "https://service/error" => Err(Error::Io(std::io::Error::other("secret-error"))),
            _ => Ok(204),
        }
    }
}

#[test]
fn one_post_per_authorized_match_with_a_fresh_deadline_and_no_secret_diagnostics() {
    let product = Product::new("tools/sync", "sync", "host", "v").unwrap();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let urls = [
        "https://service/untrusted",
        "https://service/skip",
        "http://service/plain",
        "https://service/fail",
        "https://service/slow",
        "https://service/error",
        "https://service/?secret-url",
    ];
    let mut clients = urls.map(|_| {
        Client::new(
            &product,
            Fake {
                calls: calls.clone(),
                at: Instant::now(),
            },
        )
    });
    let mut hooks: Vec<_> = urls
        .into_iter()
        .zip(&mut clients)
        .map(|(url, client)| Hook {
            authorized: !url.ends_with("untrusted"),
            event: if url.ends_with("skip") {
                "other"
            } else {
                "end"
            },
            timeout: Duration::from_secs(2),
            delivery: Delivery::Url { url, client },
        })
        .collect();
    let mut run = Run {
        tool: "sync",
        lock: None,
        offline: false,
        hooks: &mut hooks,
    };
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
    let event = || Event {
        name: "end",
        fields: &[("name", "secret-field")],
        sensitive: &["secret-field"],
    };
    assert_eq!(
        run.execute(&mut reporter, || false, || (2, event()))
            .unwrap(),
        2
    );
    assert_eq!(*calls.borrow(), &urls[3..]);
    assert_eq!(
        String::from_utf8(warnings).unwrap(),
        "warn: URL hook failed\nwarn: URL hook failed\nwarn: URL hook timed out\nwarn: URL hook failed\n"
    );
    let mut warnings = Vec::new();
    let mut reporter = Reporter::new(&mut warnings, Default::default()).unwrap();
    let huge = "\0".repeat(8192);
    let fields = [("name", huge.as_str())];
    run.execute(
        &mut reporter,
        || false,
        || {
            (
                (),
                Event {
                    fields: &fields,
                    ..event()
                },
            )
        },
    )
    .unwrap();
    assert_eq!(calls.borrow().len(), 4);
    assert_eq!(
        String::from_utf8(warnings).unwrap(),
        "warn: invalid hook payload\n".repeat(5)
    );
}
