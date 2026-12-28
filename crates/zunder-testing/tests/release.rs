use std::net::TcpStream;
use zunder_testing::Release;
use zunder_update::{Client, Error, Product};

#[test]
fn releases_are_private_signed_and_stopped_on_drop() {
    let product = Product::new("example/demo", "demo", "x86_64-unknown-linux-musl", "v").unwrap();
    let serve = || {
        Release::serve(
            "example/demo",
            "demo",
            "x86_64-unknown-linux-musl",
            "v",
            "2.0.0",
            b"synthetic",
        )
        .unwrap()
    };
    let mut first = serve();
    let second = serve();
    assert!(first.address().ip().is_loopback());
    assert_ne!(first.address(), second.address());
    let addr = first.address();
    let key = first.public_key().to_string();
    let mut client = Client::new(&product, &mut first);
    let version = client.latest().unwrap();
    assert_eq!(version.to_string(), "2.0.0");
    assert_eq!(
        client.download(&version, &key).unwrap().executable(),
        b"synthetic"
    );
    assert!(matches!(
        client.download(&version, second.public_key()),
        Err(Error::Signature(_))
    ));
    drop(first);
    assert!(TcpStream::connect(addr).is_err());
}
