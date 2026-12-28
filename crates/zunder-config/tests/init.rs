#[path = "../examples/sample/config.rs"]
mod config;
use config::Sample;
use std::fs;
use std::sync::Barrier;
use tempfile::tempdir;
use zunder_config::Loader;

#[test]
fn concurrent_init_publishes_one_complete_starter_without_live_secrets() {
    let dir = tempdir().unwrap();
    let live = dir.path().join("live.toml");
    fs::write(&live, "server.token = 'PRIVATE_SENTINEL'").unwrap();
    let loader = Loader::<Sample>::new(dir.path())
        .with_env(|k| (k == "SAMPLE_CONFIG").then(|| live.clone().into_os_string()));
    let barrier = Barrier::new(2);
    let race = || {
        barrier.wait();
        loader.init(None)
    };
    let results = std::thread::scope(|s| {
        let other = s.spawn(race);
        [race(), other.join().unwrap()]
    });
    let target = dir.path().join("sample.toml");
    let winners: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
    assert_eq!(winners, [&target]);
    let bytes = fs::read_to_string(&target).unwrap();
    assert!(!bytes.contains("PRIVATE_SENTINEL"));
    assert!(bytes.contains("8080"));
    assert_eq!(
        loader.validate(Some(&target)).unwrap().value,
        Sample::default()
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), bytes);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn init_respects_existing_configs_and_cleans_up_failed_publication() {
    let dir = tempdir().unwrap();
    let loader = Loader::<Sample>::new(dir.path());
    let legacy = dir.path().join("sample.yaml");
    fs::write(&legacy, "server: {}").unwrap();
    let target = dir.path().join("custom.toml");
    let err = loader.init(None).unwrap_err();
    assert!(err.to_string().contains("sample.yaml"));
    assert!(loader.init(Some(&target)).is_err());
    assert_eq!(fs::read_to_string(&legacy).unwrap(), "server: {}");
    fs::remove_file(legacy).unwrap();
    fs::write(&target, "preserve this").unwrap();
    assert!(loader.init(Some(&target)).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "preserve this");
    fs::remove_file(&target).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("missing", &target).unwrap();
        assert!(loader.init(Some(&target)).is_err());
        assert_eq!(
            fs::read_link(&target).unwrap(),
            std::path::Path::new("missing")
        );
        fs::remove_file(&target).unwrap();
    }
    assert!(
        loader
            .init(Some(&dir.path().join("missing/other.toml")))
            .is_err()
    );
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    assert_eq!(loader.init(Some(&target)).unwrap(), target);
    assert!(loader.load(Some(&target)).is_ok());
}
