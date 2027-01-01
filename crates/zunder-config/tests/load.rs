#[path = "../examples/sample/config.rs"]
mod config;
use config::Sample;
use std::fs;
use tempfile::tempdir;
use zunder_config::{Loader, Source};

#[test]
fn explicit_selection_tracks_supplied_and_defaulted_values_separately() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("chosen.toml");
    fs::write(&path, "[server]\nport = 8080\ntoken = 'PRIVATE_SENTINEL'").unwrap();
    let loaded = Loader::<Sample>::new(dir.path()).load(Some(&path)).unwrap();
    assert_eq!(loaded.value.server.port, 8080);
    assert_eq!(
        loaded.value.server.token.as_deref(),
        Some("PRIVATE_SENTINEL")
    );
    let port = loaded.origin(&["server", "port"]).unwrap();
    assert_eq!(port.source, Source::Flag);
    assert_eq!(port.file.as_deref(), Some(path.as_path()));
    assert!(port.trust);
    let token = loaded.origin(&["server", "token"]).unwrap();
    assert!(!token.trust);
    let host = loaded.origin(&["server", "hosts", "0"]).unwrap();
    assert_eq!(host.source, Source::Default);
    assert!(host.file.is_none());
    assert!(host.trust);
}

#[test]
fn selects_one_file_in_precedence_order_without_merging() {
    let dir = tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let repo = base.join("repo");
    let cwd = repo.join("near/work");
    let xdg = base.join("xdg");
    fs::create_dir_all(&cwd).unwrap();
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(xdg.join("sample")).unwrap();
    let paths = [
        (Source::Flag, cwd.join("flag.toml")),
        (Source::Environment, cwd.join("env.toml")),
        (Source::Ancestor, repo.join("near/sample.toml")),
        (Source::Ancestor, repo.join("sample.toml")),
        (Source::Xdg, xdg.join("sample/sample.toml")),
    ];
    for (i, (_, path)) in paths.iter().enumerate() {
        fs::write(path, format!("[server]\nport = {}", i + 1)).unwrap();
    }
    fs::write(
        &paths[4].1,
        "[server]\nport = 5\ntoken = 'PRIVATE_SENTINEL'",
    )
    .unwrap();
    for (i, (source, path)) in paths.iter().enumerate() {
        let loader = Loader::<Sample>::new(&cwd).with_env(|name| match name {
            "SAMPLE_CONFIG" if i <= 1 => Some("env.toml".into()),
            "XDG_CONFIG_HOME" => Some(xdg.clone().into_os_string()),
            _ => None,
        });
        let loaded = loader
            .load((i == 0).then_some(std::path::Path::new("flag.toml")))
            .unwrap();
        assert_eq!(loaded.value.server.port, i as u16 + 1);
        assert_eq!(loaded.value.server.token.is_some(), i == 4);
        let port = loaded.origin(&["server", "port"]).unwrap();
        assert_eq!(port.source, *source);
        assert_eq!(port.file.as_ref(), Some(path));
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn stops_at_worktree_marker_unless_tool_declares_compatibility() {
    use zunder_config::Config;
    #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    struct Compat(Sample);
    impl Config for Compat {
        const FILES: &'static [&'static str] = Sample::FILES;
        const ENV: &'static str = Sample::ENV;
        const XDG_DIR: &'static str = Sample::XDG_DIR;
        const SEARCH_ABOVE_ROOT: bool = true;
        type Trust = bool;
        fn trust(&self, source: Source, file: Option<&std::path::Path>, key: &[String]) -> bool {
            self.0.trust(source, file, key)
        }
        fn valid(&self) -> bool {
            self.0.valid()
        }
        fn starter() -> Self {
            Self(Sample::starter())
        }
    }
    let dir = tempdir().unwrap();
    let repo = dir.path().join("worktree");
    let cwd = repo.join("work");
    fs::create_dir_all(&cwd).unwrap();
    let parent = dir.path().join("sample.toml");
    fs::write(&parent, "server.port = 15").unwrap();
    let normal = Loader::<Sample>::new(&cwd);
    assert_eq!(normal.load(None).unwrap().value.server.port, 15);
    fs::write(repo.join(".git"), "gitdir: ../main/.git/worktrees/worktree").unwrap();
    fs::create_dir_all(dir.path().join(".config/sample")).unwrap();
    fs::write(
        dir.path().join(".config/sample/sample.toml"),
        "server.port = 16",
    )
    .unwrap();
    let normal = normal.with_env(|k| match k {
        "XDG_CONFIG_HOME" => Some("relative".into()),
        "HOME" => Some(dir.path().into()),
        _ => None,
    });
    let xdg = normal.load(None).unwrap();
    assert_eq!(xdg.value.server.port, 16);
    assert_eq!(xdg.origin(&["server", "port"]).unwrap().source, Source::Xdg);
    let compat = Loader::<Compat>::new(&cwd).load(None).unwrap();
    let above = compat.origin(&["server", "port"]).unwrap();
    assert_eq!(above.source, Source::AboveRoot);
    assert_eq!(above.file, Some(parent.canonicalize().unwrap()));
    assert!(!above.trust);
    #[cfg(unix)]
    {
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink(&cwd, &alias).unwrap();
        let via_alias = Loader::<Compat>::new(&alias).load(None).unwrap();
        let origin = via_alias.origin(&["server", "port"]).unwrap();
        assert_eq!(origin.source, Source::AboveRoot);
        assert_eq!(origin.file, above.file);
        assert!(!origin.trust);
    }
    fs::write(repo.join("sample.toml"), "server.port = 17").unwrap();
    assert_eq!(normal.load(None).unwrap().value.server.port, 17);
}

#[test]
fn ambiguity_lists_every_conflict_even_with_transition_codecs_off() {
    let dir = tempdir().unwrap();
    let loader = Loader::<Sample>::new(dir.path());
    for name in ["sample.toml", "sample.yaml", "sample.json"] {
        fs::write(dir.path().join(name), "").unwrap();
    }
    let error = loader.load(None).err().unwrap().to_string();
    for name in ["sample.toml", "sample.yaml", "sample.json"] {
        assert!(error.contains(name));
    }
    assert!(
        loader
            .load(Some(std::path::Path::new("sample.toml")))
            .is_ok()
    );
}

#[test]
fn validate_requires_a_file_and_shares_load_checks() {
    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let loader = Loader::<Sample>::new(dir.path());
    let defaults = loader.load(None).unwrap();
    assert_eq!(defaults.value, Sample::default());
    assert!(
        defaults
            .origins
            .values()
            .all(|o| o.source == Source::Default && o.file.is_none())
    );
    assert_eq!(loader.validate(None).err().unwrap().code, "config.missing");
    let file = dir.path().join("sample.toml");
    for text in [
        "server.port = 0",
        "server.port = 'PRIVATE_SENTINEL'",
        "PRIVATE_SENTINEL = [",
    ] {
        fs::write(&file, text).unwrap();
        let err = loader.validate(None).err().unwrap();
        assert_eq!(err, loader.load(None).err().unwrap());
        assert!(!format!("{err:?} {err}").contains("PRIVATE_SENTINEL"));
        assert!(err.to_string().contains("sample.toml"));
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }
}

#[test]
fn a_bad_selection_never_falls_through_to_a_valid_parent() {
    let dir = tempdir().unwrap();
    let work = dir.path().join("work");
    fs::create_dir(&work).unwrap();
    fs::write(dir.path().join("sample.toml"), "server.port = 5").unwrap();
    let loader = Loader::<Sample>::new(&work);
    let absent = work.join("absent.toml");
    assert!(loader.load(Some(&absent)).is_err());
    let env = Loader::<Sample>::new(&work)
        .with_env(|k| (k == "SAMPLE_CONFIG").then(|| absent.clone().into_os_string()));
    assert!(env.load(None).is_err());
    let selected = work.join("sample.toml");
    fs::create_dir(&selected).unwrap();
    assert!(loader.load(None).is_err());
    fs::remove_dir(&selected).unwrap();
    for bytes in [&b"unknown = true"[..], &[0xff], b"server.port = 0"] {
        fs::write(&selected, bytes).unwrap();
        assert!(loader.load(None).is_err());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        fs::remove_file(&selected).unwrap();
        symlink("missing", &selected).unwrap();
        assert!(loader.load(None).is_err());
        fs::remove_file(&selected).unwrap();
        symlink("/dev/null", &selected).unwrap();
        assert!(loader.load(None).is_err());
    }
}

#[test]
fn transition_reads_match_toml_and_never_rewrite_the_source() {
    let dir = tempdir().unwrap();
    let loader = Loader::<Sample>::new(dir.path());
    let expected = Sample {
        server: config::Server {
            port: 45,
            token: Some("PRIVATE_SENTINEL".into()),
            hosts: vec!["a".into(), "b".into()],
        },
    };
    for (name, enabled, text, invalid) in [
        (
            "sample.toml",
            true,
            "[server]\nport = 45\ntoken = 'PRIVATE_SENTINEL'\nhosts = ['a', 'b']",
            "server.port = '45'",
        ),
        (
            "sample.json",
            cfg!(feature = "json"),
            r#"{"server":{"port":45,"token":"PRIVATE_SENTINEL","hosts":["a","b"]}}"#,
            r#"{"server":{"port":"45"}}"#,
        ),
        (
            "sample.yaml",
            cfg!(feature = "yaml"),
            "server:\n  port: 45\n  token: PRIVATE_SENTINEL\n  hosts: [a, b]",
            "server:\n  port: '45'",
        ),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        if enabled {
            let loaded = loader.load(None).unwrap();
            assert_eq!(loaded.value, expected);
            assert_eq!(loader.validate(None).unwrap().value, expected);
            let host = loaded.origin(&["server", "hosts", "1"]).unwrap();
            assert_eq!(host.source, Source::Ancestor);
            assert_eq!(host.file, Some(path.canonicalize().unwrap()));
            assert!(!host.trust);
        } else {
            assert_eq!(loader.load(None).err().unwrap().code, "config.codec");
            fs::write(&path, "server.port = 45").unwrap();
            assert!(loader.load(None).is_err());
            fs::write(&path, text).unwrap();
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        fs::write(&path, invalid).unwrap();
        assert!(loader.validate(None).is_err());
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn changing_sources_recomputes_trust_including_defaults() {
    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let loader = Loader::<Sample>::new(dir.path());
    let file = dir.path().join("sample.toml");
    fs::write(&file, "server.hosts = ['localhost']").unwrap();
    let explicit = loader.load(Some(&file)).unwrap();
    let host = ["server", "hosts", "0"];
    assert!(!explicit.origin(&host).unwrap().trust);
    fs::remove_file(file).unwrap();
    let defaults = loader.load(None).unwrap();
    assert_eq!(explicit.value, defaults.value);
    assert!(defaults.origin(&host).unwrap().trust);
}

#[test]
fn invalid_defaults_fail_even_without_a_file() {
    use zunder_config::Config;
    #[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    struct RequiredPort(Sample);
    impl Config for RequiredPort {
        const FILES: &'static [&'static str] = Sample::FILES;
        const ENV: &'static str = Sample::ENV;
        const XDG_DIR: &'static str = Sample::XDG_DIR;
        type Trust = ();
        fn trust(&self, _: Source, _: Option<&std::path::Path>, _: &[String]) {}
        fn valid(&self) -> bool {
            self.0.server.port != 8080
        }
        fn starter() -> Self {
            Self(Sample::starter())
        }
    }
    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let loader = Loader::<RequiredPort>::new(dir.path());
    assert_eq!(loader.load(None).err().unwrap().code, "config.defaults");
    assert!(loader.init(None).is_err());
    assert!(!dir.path().join("sample.toml").exists());
}

#[test]
fn rejects_positional_structs_instead_of_trusting_their_values_as_defaults() {
    let dir = tempdir().unwrap();
    let loader = Loader::<Sample>::new(dir.path());
    for (name, text) in [
        ("sample.toml", r#"server = [81, "synthetic", ["remote"]]"#),
        #[cfg(feature = "json")]
        ("sample.json", r#"{"server":[81,"synthetic",["remote"]]}"#),
        #[cfg(feature = "json")]
        ("sample.json", r#"[{"hosts":["remote"]}]"#),
        #[cfg(feature = "yaml")]
        ("sample.yaml", "server: [81, synthetic, [remote]]"),
        #[cfg(feature = "yaml")]
        ("sample.yaml", "- hosts: [remote]"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        assert!(loader.load(Some(&path)).is_err(), "{text}");
        assert!(loader.validate(Some(&path)).is_err(), "{text}");
    }
}

#[cfg(unix)]
#[test]
fn symlinked_working_directory_uses_the_physical_repository_boundary() {
    use std::os::unix::fs::symlink;

    let dir = tempdir().unwrap();
    let repo = dir.path().join("repo");
    let inside = repo.join("inside");
    let alias = dir.path().join("alias");
    let root = repo.join("sample.toml");
    let xdg = dir.path().join("xdg");
    fs::create_dir_all(&inside).unwrap();
    fs::create_dir_all(xdg.join("sample")).unwrap();
    fs::write(xdg.join("sample/sample.toml"), "server.port = 42").unwrap();
    fs::write(dir.path().join("sample.toml"), "server.port = 6777").unwrap();
    symlink(&inside, &alias).unwrap();
    let loader = Loader::<Sample>::new(&alias)
        .with_env(|k| (k == "XDG_CONFIG_HOME").then(|| xdg.clone().into_os_string()));
    let marker = repo.join(".git");
    fs::create_dir(&marker).unwrap();
    for worktree in [false, true] {
        if worktree {
            fs::remove_dir(&marker).unwrap();
            fs::write(&marker, "gitdir: ../main/.git/worktrees/repo").unwrap();
        }
        fs::write(&root, "server.port = 2333").unwrap();
        let loaded = loader.load(None).unwrap();
        assert_eq!(loaded.value.server.port, 2333);
        assert_eq!(
            loaded.origin(&["server", "port"]).unwrap().file,
            Some(root.canonicalize().unwrap())
        );
        fs::remove_file(&root).unwrap();
        assert_eq!(loader.validate(None).unwrap().value.server.port, 42);
    }
    fs::remove_dir(inside).unwrap();
    assert!(loader.load(None).is_err());
    assert!(loader.validate(None).is_err());
}

#[cfg(feature = "yaml")]
#[test]
fn yaml_field_indices_cannot_supply_trusted_defaults() {
    let dir = tempdir().unwrap();
    let work = dir.path().canonicalize().unwrap().join("work");
    fs::create_dir(&work).unwrap();
    fs::write(dir.path().join("sample.toml"), "server.port = 5").unwrap();
    let path = work.join("sample.yaml");
    let loader = Loader::<Sample>::new(&work);

    for (flag, source) in [
        (None, Source::Ancestor),
        (Some(path.as_path()), Source::Flag),
    ] {
        for invalid in [
            "0: {token: synthetic, hosts: [remote]}",
            "server: {1: synthetic, 2: [remote]}",
        ] {
            fs::write(&path, invalid).unwrap();
            let error = loader.load(flag).err().expect("accepted YAML field index");
            assert_eq!(error.code, "config.invalid");
            assert_eq!(loader.validate(flag).err().unwrap(), error);
            assert!(error.to_string().contains("sample.yaml"));
            assert!(!format!("{error:?} {error}").contains("synthetic"));
        }

        fs::write(&path, "server: {token: synthetic, hosts: [remote]}").unwrap();
        for loaded in [loader.load(flag).unwrap(), loader.validate(flag).unwrap()] {
            assert_eq!(loaded.value.server.token.as_deref(), Some("synthetic"));
            assert_eq!(loaded.value.server.hosts, ["remote"]);
            for key in [&["server", "token"][..], &["server", "hosts", "0"]] {
                let origin = loaded.origin(key).unwrap();
                assert_eq!(origin.source, source);
                assert_eq!(origin.file.as_ref(), Some(&path));
                assert!(!origin.trust);
            }
            let port = loaded.origin(&["server", "port"]).unwrap();
            assert_eq!(port.source, Source::Default);
            assert!(port.file.is_none());
            assert!(port.trust);
        }
    }
}

#[test]
fn report_distinguishes_empty_maps_absent_sections_and_hidden_entries() {
    use serde::{Deserialize, Serialize};
    use std::{collections::BTreeMap, path::Path};
    use zunder_config::Config;

    type Hosts = BTreeMap<String, String>;

    #[derive(Deserialize, Serialize, schemars::JsonSchema)]
    struct Local {
        #[serde(default = "defaults", skip_serializing)]
        hosts: Hosts,
    }

    fn defaults() -> Hosts {
        Hosts::from([("PRIVATE_HOST".into(), "PRIVATE_ADDRESS".into())])
    }

    #[derive(Default, Deserialize, Serialize, schemars::JsonSchema)]
    #[serde(default)]
    struct Settings {
        #[serde(skip_serializing_if = "Hosts::is_empty")]
        empty: Hosts,
        #[serde(skip_serializing_if = "Option::is_none")]
        optional: Option<Hosts>,
        #[serde(skip_serializing_if = "Option::is_none")]
        local: Option<Local>,
    }

    impl Config for Settings {
        const FILES: &'static [&'static str] = Sample::FILES;
        const ENV: &'static str = Sample::ENV;
        const XDG_DIR: &'static str = Sample::XDG_DIR;
        type Trust = bool;

        fn trust(&self, source: Source, _: Option<&Path>, _: &[String]) -> bool {
            source == Source::Default
        }
        fn valid(&self) -> bool {
            true
        }
        fn has_hidden_map_entries(&self) -> Option<bool> {
            // Local never serializes hosts, including the empty map.
            self.local.as_ref().map(|local| !local.hosts.is_empty())
        }
        fn starter() -> Self {
            Self::default()
        }
    }

    let dir = tempdir().unwrap();
    let loader = Loader::<Settings>::new(dir.path());
    let path = dir.path().join("input.toml");
    let keys: &[&[&str]] = &[&["empty"], &["optional"], &["local"], &["local", "hosts"]];
    for (input, omitted, source) in [
        ("", false, Source::Default),
        ("optional = {}", false, Source::Default),
        ("[local]", true, Source::Default),
        ("[local.hosts]", false, Source::Flag),
        ("[local.hosts]\nname = 'address'", true, Source::Flag),
        (
            "[empty]\nname = 'address'\n[local.hosts]",
            true,
            Source::Flag,
        ),
    ] {
        fs::write(&path, input).unwrap();
        let (loaded, hidden) = loader.load_for_report(Some(&path), keys).unwrap();
        assert_eq!(hidden, omitted, "{input}");
        let origin = loaded.origin(&["local", "hosts"]).unwrap();
        assert_eq!(origin.source, source);
        assert_eq!(origin.trust, source == Source::Default);
        assert!(loaded.origin(&["local", "hosts", "PRIVATE_HOST"]).is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), input);
    }
}

#[test]
fn skipped_recursive_sections_stop_at_absent_children() {
    use serde::{Deserialize, Serialize};
    use std::{collections::BTreeMap, path::Path};
    use zunder_config::Config;

    type Hosts = BTreeMap<String, String>;

    #[derive(Deserialize, Serialize, schemars::JsonSchema)]
    struct Group {
        #[serde(default = "defaults", skip_serializing_if = "Hosts::is_empty")]
        hosts: Hosts,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        child: Option<Box<Group>>,
    }

    fn defaults() -> Hosts {
        Hosts::from([("PRIVATE_HOST".into(), "PRIVATE_ADDRESS".into())])
    }

    #[derive(Default, Deserialize, Serialize, schemars::JsonSchema)]
    struct Settings {
        #[serde(default, skip_serializing_if = "skip_group")]
        group: Option<Group>,
    }

    fn skip_group(value: &Option<Group>) -> bool {
        value
            .as_ref()
            .is_none_or(|group| group.hosts == defaults() && group.child.is_none())
    }

    impl Config for Settings {
        const FILES: &'static [&'static str] = Sample::FILES;
        const ENV: &'static str = Sample::ENV;
        const XDG_DIR: &'static str = Sample::XDG_DIR;
        type Trust = bool;

        fn trust(&self, source: Source, _: Option<&Path>, _: &[String]) -> bool {
            source == Source::Default
        }
        fn valid(&self) -> bool {
            true
        }
        fn starter() -> Self {
            Self::default()
        }
    }

    let dir = tempdir().unwrap();
    let loader = Loader::<Settings>::new(dir.path());
    let path = dir.path().join("input.toml");
    let keys: &[&[&str]] = &[
        &["group"],
        &["group", "hosts"],
        &["group", "child"],
        &["group", "child", "hosts"],
    ];
    for (input, omitted) in [
        ("", false),
        ("[group]", true),
        ("[group.hosts]", false),
        ("[group.hosts]\n[group.child]", true),
        ("[group.hosts]\n[group.child.hosts]", false),
    ] {
        fs::write(&path, input).unwrap();
        let (loaded, hidden) = loader.load_for_report(Some(&path), keys).unwrap();
        assert_eq!(hidden, omitted, "{input}");
        let child = loaded.origin(&["group", "child", "hosts"]).unwrap();
        assert_eq!(child.trust, !input.contains("child.hosts"));
        assert_eq!(fs::read_to_string(&path).unwrap(), input);
    }
}

#[test]
fn report_preserves_a_required_sibling_when_comparing_a_default_map() {
    use serde::{Deserialize, Serialize};
    use std::{collections::BTreeMap, path::Path};
    use zunder_config::Config;

    type Hosts = BTreeMap<String, String>;

    #[derive(Deserialize, Serialize, schemars::JsonSchema)]
    struct Server {
        name: String,
        #[serde(default, skip_serializing_if = "skip_hosts")]
        hosts: Hosts,
    }

    fn skip_hosts(hosts: &Hosts) -> bool {
        !hosts.is_empty()
    }

    fn server() -> Server {
        Server {
            name: "PRIVATE_SERVER".into(),
            hosts: Hosts::from([("PRIVATE_HOST".into(), "PRIVATE_ADDRESS".into())]),
        }
    }

    #[derive(Deserialize, Serialize, schemars::JsonSchema)]
    struct Profile {
        #[serde(default = "server")]
        server: Server,
    }

    impl Config for Profile {
        const FILES: &'static [&'static str] = Sample::FILES;
        const ENV: &'static str = Sample::ENV;
        const XDG_DIR: &'static str = Sample::XDG_DIR;
        type Trust = bool;
        fn trust(&self, source: Source, _: Option<&Path>, _: &[String]) -> bool {
            source == Source::Default
        }
        fn valid(&self) -> bool {
            true
        }
        fn starter() -> Self {
            Self { server: server() }
        }
    }

    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let loader = Loader::<Profile>::new(dir.path());
    let keys: &[&[&str]] = &[&["server", "name"], &["server", "hosts"]];
    let (loaded, omitted) = loader.load_for_report(None, keys).unwrap();
    assert!(omitted);
    assert_eq!(loaded.value.server.name, "PRIVATE_SERVER");
    assert_eq!(loaded.value.server.hosts.len(), 1);
    for key in keys {
        let source = loaded.origin(key).unwrap();
        assert_eq!(source.source, Source::Default);
        assert!(source.trust && source.file.is_none());
    }
}

#[test]
fn report_distinguishes_declared_fields_from_flattened_entries() {
    use serde::{Deserialize, Serialize};
    use std::{collections::BTreeMap, path::Path};
    use zunder_config::Config;

    #[derive(Deserialize, Serialize, schemars::JsonSchema)]
    struct Server {
        #[serde(default)]
        jobs: u32,
        #[serde(flatten)]
        extra: BTreeMap<String, String>,
    }

    fn server() -> Server {
        Server {
            jobs: 1,
            extra: BTreeMap::new(),
        }
    }

    fn skip_server(value: &Server) -> bool {
        value.jobs == 1 && value.extra.is_empty()
    }

    #[derive(Deserialize, Serialize, schemars::JsonSchema)]
    struct Profile {
        #[serde(default = "server", skip_serializing_if = "skip_server")]
        server: Server,
    }

    impl Config for Profile {
        const FILES: &'static [&'static str] = Sample::FILES;
        const ENV: &'static str = Sample::ENV;
        const XDG_DIR: &'static str = Sample::XDG_DIR;
        type Trust = bool;
        fn trust(&self, source: Source, _: Option<&Path>, _: &[String]) -> bool {
            source == Source::Default
        }
        fn valid(&self) -> bool {
            true
        }
        fn starter() -> Self {
            Self { server: server() }
        }
    }

    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let loader = Loader::<Profile>::new(dir.path());
    let keys: &[&[&str]] = &[&["server"], &["server", "jobs"]];
    let ordinary = loader.load_with_parents(None, keys).unwrap();
    assert_eq!(ordinary.value.server.jobs, 1);
    assert!(ordinary.value.server.extra.is_empty());
    let diagnostic = loader.load_for_report(None, keys).err().unwrap();
    assert_eq!(diagnostic.code, "config.omissions");
    assert!(diagnostic.location.is_none());

    let path = dir.path().join("PRIVATE.toml");
    for (input, omitted) in [
        ("server.jobs = 1", false),
        ("server.jobs = 1\nserver.PRIVATE = 'PRIVATE'", true),
    ] {
        fs::write(&path, input).unwrap();
        let (loaded, actual) = loader.load_for_report(Some(&path), keys).unwrap();
        assert_eq!(actual, omitted);
        let jobs = loaded.origin(&["server", "jobs"]).unwrap();
        assert_eq!(jobs.source, Source::Flag);
        assert!(!jobs.trust);
    }
}

#[test]
fn editor_resolves_once_and_validates_the_same_snapshot_with_provenance() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("chosen.toml");
    let loader = Loader::<Sample>::new(dir.path());
    let (source, selected) = loader.discover(Some(&path)).unwrap().unwrap();
    assert_eq!(source, Source::Flag);
    assert_eq!(selected, path);
    let snapshot = serde_json::json!({"server": {"port": 8192}});
    fs::write(&path, "invalid").unwrap();
    let loaded = Loader::<Sample>::from_document(&snapshot, source, &selected).unwrap();
    assert_eq!(loaded.value.server.port, 8192);
    let port = loaded.origin(&["server", "port"]).unwrap();
    assert_eq!(port.source, source);
    assert_eq!(port.file.as_ref(), Some(&path));
    assert!(port.trust);
    assert_eq!(
        loaded.origin(&["server", "hosts", "0"]).unwrap().source,
        Source::Default
    );
    for invalid in [
        serde_json::json!({"server": {"port": 0}}),
        serde_json::json!({"server": {"port": "PRIVATE_SENTINEL"}}),
    ] {
        let error = Loader::<Sample>::from_document(&invalid, source, &path)
            .err()
            .unwrap();
        assert_eq!(error.code, "config.invalid");
        assert!(!error.to_string().contains("PRIVATE_SENTINEL"));
    }
    assert!(Loader::<Sample>::from_document(&snapshot, Source::Default, &path).is_err());
    assert_eq!(Loader::<Sample>::find_in(dir.path()).unwrap(), None);
    let named = dir.path().join("sample.toml");
    fs::write(&named, "").unwrap();
    assert_eq!(Loader::<Sample>::find_in(dir.path()).unwrap(), Some(named));
    fs::write(dir.path().join("sample.json"), "{}").unwrap();
    assert_eq!(
        Loader::<Sample>::find_in(dir.path()).unwrap_err().code,
        "config.ambiguous"
    );
}
