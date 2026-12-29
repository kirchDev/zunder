#![cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::path::Path;
use zunder_testing::{Fault, Frozen};

#[test]
fn unavailable_or_corrupt_releases_are_not_drift() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        Frozen::load("forgemap", dir.path()),
        Err(Fault::Input)
    ));
    std::fs::write(
        dir.path().join("forgemap-x86_64-unknown-linux-musl.tar.gz"),
        b"broken",
    )
    .unwrap();
    assert!(matches!(
        Frozen::load("forgemap", dir.path()),
        Err(Fault::Integrity)
    ));
}

#[test]
#[ignore = "requires ZUNDER_FIXTURE_CACHE containing the pinned releases"]
fn replay_every_frozen_case_before_migration() {
    let cache = std::env::var_os("ZUNDER_FIXTURE_CACHE").expect("missing fixture cache");
    for (tool, count) in [("forgemap", 3), ("bumpthis", 4), ("gitignore-sync", 4)] {
        let frozen = Frozen::load(tool, Path::new(&cache)).unwrap();
        assert_eq!(frozen.cases().len(), count);
        assert_eq!(frozen.cases().contains_key("mcp"), tool != "gitignore-sync");
        for (name, case) in frozen.cases() {
            println!("{tool} {name}");
            case.compare(frozen.binary(), frozen.binary()).unwrap();
        }
    }
}
