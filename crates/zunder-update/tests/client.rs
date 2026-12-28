use std::{io::Cursor, time::Instant};
use zunder_update::{Client, Error, Product, Response, Transport};

struct Fake(Vec<u8>, Option<u64>);
impl Transport for Fake {
    type Body = Cursor<Vec<u8>>;
    fn get(&mut self, url: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
        assert_eq!(
            url,
            "https://api.github.com/repos/kirchDev/demo/releases/latest"
        );
        Ok(Response::Ok {
            body: Cursor::new(self.0.clone()),
            length: self.1,
        })
    }
}
#[test]
fn latest_reads_a_bounded_response_and_requires_the_product_tag() {
    let product = Product::new(
        "kirchDev/demo",
        "demo",
        "x86_64-unknown-linux-musl",
        "demo-v",
    )
    .unwrap();
    let data = br#"{"tag_name":"demo-v1.2.3"}"#;
    let lookup = |bytes: Vec<u8>, len| Client::new(&product, Fake(bytes, len)).latest();
    assert_eq!(lookup(data.to_vec(), None).unwrap().to_string(), "1.2.3");
    assert!(lookup(br#"{"tag_name":"v1.2.3"}"#.to_vec(), None).is_err());
    assert!(lookup(data.to_vec(), Some(999)).is_err());
    assert!(lookup(data.to_vec(), Some(1)).is_err());
    let mut excess = data.to_vec();
    excess.resize(1024 * 1024 + 1, b' ');
    assert!(lookup(excess, None).is_err());
}

#[test]
fn the_deadline_applies_to_the_last_body_read() {
    use std::{
        cell::Cell,
        io::{Read, Result as IoResult},
        rc::Rc,
        time::Duration,
    };
    struct Slow(Rc<Cell<Instant>>);
    impl Read for Slow {
        fn read(&mut self, buf: &mut [u8]) -> IoResult<usize> {
            self.0.set(self.0.get() + Duration::from_secs(6));
            (&br#"{"tag_name":"v1.0.0"}"#[..]).read(buf)
        }
    }
    impl Transport for Slow {
        type Body = Slow;
        fn now(&self) -> Instant {
            self.0.get()
        }
        fn get(&mut self, _: &str, deadline: Instant) -> Result<Response<Slow>, Error> {
            assert_eq!(deadline - self.now(), Duration::from_secs(5));
            Ok(Response::Ok {
                length: None,
                body: Slow(self.0.clone()),
            })
        }
    }
    let p = Product::new("kirchDev/demo", "demo", "x86_64-unknown-linux-musl", "v").unwrap();
    let mut client = Client::new(&p, Slow(Rc::new(Cell::new(Instant::now()))));
    assert!(matches!(client.latest(), Err(Error::Timeout)));
}

#[test]
fn redirects_cannot_downgrade_https_or_leave_release_hosts() {
    struct Redirect(&'static str, usize);
    impl Transport for Redirect {
        type Body = std::io::Empty;
        fn get(&mut self, _: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
            self.1 += 1;
            assert!(
                self.1
                    <= if self.0 == "https://github.com/download" {
                        6
                    } else {
                        1
                    }
            );
            Ok(Response::Redirect(self.0.into()))
        }
    }
    let p = Product::new("kirchDev/demo", "demo", "x86_64-unknown-linux-musl", "v").unwrap();
    for target in [
        "http://github.com/download",
        "https://unrelated.example/download",
        "https://github.com@other.example/download",
        "https://github.com/download",
    ] {
        assert!(matches!(
            Client::new(&p, Redirect(target, 0)).latest(),
            Err(Error::Transport)
        ));
    }
}
