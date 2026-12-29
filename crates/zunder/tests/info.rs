use clap::Subcommand;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::ExitCode};
use zunder::{App, BuildIdentity, Info, Outcome};
use zunder_config::{Config, Loader, Source};

#[derive(Subcommand)]
enum Tool {
    Validate,
    Doctor,
}

fn sample<'a>(info: Info<'a>) -> App<'a, Tool> {
    App::new("sample", "1.0.0", |command, _| match command {
        Tool::Validate => Outcome::Success("validate\n".into()),
        Tool::Doctor => Outcome::Success("doctor\n".into()),
    })
    .info(info)
}

fn capture<C: Subcommand>(app: App<C>, args: &[&str], status: u8) -> (String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = app.run_from(args, &mut out, &mut err);
    let streams = (
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    );
    assert_eq!(code, ExitCode::from(status), "{streams:?}");
    assert!(!format!("{streams:?}").contains("PRIVATE"));
    streams
}

fn release() -> BuildIdentity {
    BuildIdentity::release("1.0.0", Some("1.0.0")).unwrap()
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default)]
struct Common {
    #[serde(skip_serializing_if = "String::is_empty")]
    zone: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    region: Option<u16>,
    capacity: Weight,
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    metadata: serde_json::Value,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Extras {
    #[serde(flatten)]
    entries: BTreeMap<String, String>,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default)]
struct Settings {
    #[serde(flatten)]
    common: Common,
    jobs: u32,
    #[serde(rename = "PRIVATE_KEY")]
    token: String,
    hosts: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "empty_server")]
    server: Option<Server>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sparse: Option<Server>,
    nested: Option<FlattenedServer>,
    extras: Option<Extras>,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default)]
struct FlattenedServer {
    threads: u32,
    #[serde(rename = "dry-run")]
    dry_run: bool,
    label: String,
    ratio: f64,
    limit: Option<i32>,
    weight: Weight,
    #[serde(default = "default_hosts")]
    hosts: BTreeMap<String, String>,
    worker: Option<Box<FlattenedServer>>,
    #[serde(flatten)]
    common: Common,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Weight(i16);

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default)]
struct Server {
    threads: u32,
    #[serde(rename = "PRIVATE_PROFILE")]
    profile: String,
}

fn default_hosts() -> BTreeMap<String, String> {
    BTreeMap::from([("PRIVATE_HOST".into(), "PRIVATE_ADDRESS".into())])
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct HostConfig {
    #[serde(default)]
    jobs: u32,
    #[serde(default = "default_hosts", skip_serializing_if = "is_default_hosts")]
    hosts: BTreeMap<String, String>,
}

fn is_default_hosts(hosts: &BTreeMap<String, String>) -> bool {
    hosts == &default_hosts()
}

impl Config for HostConfig {
    const FILES: &'static [&'static str] = Settings::FILES;
    const ENV: &'static str = Settings::ENV;
    const XDG_DIR: &'static str = Settings::XDG_DIR;
    type Trust = bool;

    fn trust(&self, source: Source, _: Option<&Path>, _: &[String]) -> bool {
        source == Source::Default
    }
    fn valid(&self) -> bool {
        true
    }
    fn starter() -> Self {
        Self {
            jobs: 0,
            hosts: default_hosts(),
        }
    }
}

#[test]
fn report_omissions_include_populated_maps_hidden_by_serialization() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let build = release();
    let app = || {
        sample(Info::new(&build).config(
            Loader::<HostConfig>::new(dir.path()),
            &[&["jobs"], &["hosts"]],
            |trusted| if *trusted { "trusted" } else { "untrusted" },
        ))
    };
    for (input, omitted, jobs, hosts) in [
        (None, true, "default", "default"),
        (Some(("PRIVATE.toml", "")), true, "default", "default"),
        (Some(("PRIVATE.json", "{}")), true, "default", "default"),
        (Some(("PRIVATE.yaml", "jobs: 0")), true, "flag", "default"),
        (Some(("PRIVATE.toml", "[hosts]")), false, "default", "flag"),
        (
            Some(("PRIVATE.toml", "[hosts]\nPRIVATE_HOST = 'PRIVATE_ADDRESS'")),
            true,
            "default",
            "flag",
        ),
        (
            Some(("PRIVATE.toml", "[hosts]\nPRIVATE_HOST = 'PRIVATE_OTHER'")),
            true,
            "default",
            "flag",
        ),
    ] {
        let mut args = vec!["sample", "info", "-vv"];
        let path = input.map(|(file, text)| {
            let path = dir.path().join(file);
            fs::write(&path, text).unwrap();
            args.extend(["--config", file]);
            path
        });
        let config = Loader::<HostConfig>::new(dir.path())
            .load(path.as_deref())
            .unwrap();
        assert_eq!(!config.value.hosts.is_empty(), omitted);
        let trust = |source: &str| {
            if source == "default" {
                "trusted"
            } else {
                "untrusted"
            }
        };
        let (human, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        assert!(human.contains(&format!("hosts: {hosts} ({})", trust(hosts))));
        assert_eq!(human.contains("omitted"), omitted);
        let json = capture(app(), &[&args[..], &["--json"]].concat(), 0);
        assert_eq!(
            json,
            capture(app(), &[&args[..], &["--format=json"]].concat(), 0)
        );
        assert!(json.1.is_empty());
        let doc: Value = serde_json::from_str(&json.0).unwrap();
        assert_eq!(
            doc["data"]["config"],
            json!({
                "keys": [
                    {"key":"jobs", "source":jobs, "trust":trust(jobs)},
                    {"key":"hosts", "source":hosts, "trust":trust(hosts)}
                ],
                "omitted":omitted
            })
        );
    }
}

#[test]
fn omissions_do_not_depend_on_disclosing_the_map_name() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let build = release();
    let app = || {
        sample(Info::new(&build).config(
            Loader::<HostConfig>::new(dir.path()),
            &[&["jobs"]],
            |_| "trusted",
        ))
    };
    let (human, err) = capture(app(), &["sample", "info"], 0);
    assert!(err.is_empty() && human.contains("omitted") && !human.contains("hosts"));
    let json = capture(app(), &["sample", "info", "--json"], 0);
    assert_eq!(
        json,
        capture(app(), &["sample", "info", "--format=json"], 0)
    );
    let doc: Value = serde_json::from_str(&json.0).unwrap();
    assert_eq!(
        doc["data"]["config"],
        json!({
            "keys": [{"key":"jobs", "source":"default", "trust":"trusted"}],
            "omitted":true
        })
    );
}

#[test]
fn report_finds_default_entries_beneath_a_skipped_section() {
    #[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
    struct Profile {
        #[serde(default = "HostConfig::starter", skip_serializing_if = "skip_server")]
        server: HostConfig,
    }

    fn skip_server(server: &HostConfig) -> bool {
        server.jobs == 0 && is_default_hosts(&server.hosts)
    }

    impl Config for Profile {
        const FILES: &'static [&'static str] = Settings::FILES;
        const ENV: &'static str = Settings::ENV;
        const XDG_DIR: &'static str = Settings::XDG_DIR;
        type Trust = bool;

        fn trust(&self, source: Source, _: Option<&Path>, _: &[String]) -> bool {
            source == Source::Default
        }
        fn valid(&self) -> bool {
            true
        }
        fn starter() -> Self {
            Self {
                server: HostConfig::starter(),
            }
        }
    }

    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(".git")).unwrap();
    let build = release();
    let app = || {
        sample(Info::new(&build).config(
            Loader::<Profile>::new(dir.path()),
            &[&["server"], &["server", "jobs"], &["server", "hosts"]],
            |trusted| if *trusted { "trusted" } else { "untrusted" },
        ))
    };
    for (input, omitted) in [
        (None, true),
        (Some(("PRIVATE.toml", "[server]")), true),
        (Some(("PRIVATE.json", r#"{"server":{}}"#)), true),
        (Some(("PRIVATE.yaml", "server: {}")), true),
        (Some(("PRIVATE.toml", "[server.hosts]")), false),
    ] {
        let mut args = vec!["sample", "info", "-vv"];
        if let Some((file, text)) = input {
            fs::write(dir.path().join(file), text).unwrap();
            args.extend(["--config", file]);
        }
        let (human, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        assert_eq!(human.contains("omitted"), omitted, "{input:?}");
        let json = capture(app(), &[&args[..], &["--json"]].concat(), 0);
        assert_eq!(
            json,
            capture(app(), &[&args[..], &["--format=json"]].concat(), 0)
        );
        assert!(json.1.is_empty());
        let doc: Value = serde_json::from_str(&json.0).unwrap();
        let config = &doc["data"]["config"];
        assert_eq!(config["omitted"], omitted);
        assert_eq!(
            config["keys"][0]["source"],
            if input.is_some() { "flag" } else { "default" }
        );
        assert_eq!(
            config["keys"][2],
            json!({
                "key":"server.hosts",
                "source": if omitted {"default"} else {"flag"},
                "trust": if omitted {"trusted"} else {"untrusted"}
            })
        );
    }
}

#[test]
fn report_requires_a_typed_answer_when_skipped_siblings_cannot_be_rebuilt() {
    #[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema, PartialEq)]
    struct Named {
        name: String,
        #[serde(default)]
        hosts: BTreeMap<String, String>,
    }

    fn named() -> Named {
        Named {
            name: "PRIVATE_NAME".into(),
            hosts: default_hosts(),
        }
    }

    fn skip_named(group: &Named) -> bool {
        group == &named()
    }

    fn local() -> HostConfig {
        HostConfig {
            jobs: 1,
            hosts: BTreeMap::new(),
        }
    }

    fn skip_local(group: &HostConfig) -> bool {
        group.jobs == 1 && group.hosts.is_empty()
    }

    #[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
    struct Profile<const TYPED: bool> {
        #[serde(default = "named", skip_serializing_if = "skip_named")]
        remote: Named,
        #[serde(default = "local", skip_serializing_if = "skip_local")]
        local: HostConfig,
    }

    impl<const TYPED: bool> Config for Profile<TYPED> {
        const FILES: &'static [&'static str] = Settings::FILES;
        const ENV: &'static str = Settings::ENV;
        const XDG_DIR: &'static str = Settings::XDG_DIR;
        type Trust = bool;

        fn trust(&self, source: Source, _: Option<&Path>, _: &[String]) -> bool {
            source == Source::Default
        }
        fn valid(&self) -> bool {
            true
        }
        fn starter() -> Self {
            Self {
                remote: named(),
                local: local(),
            }
        }
        fn has_hidden_map_entries(&self) -> Option<bool> {
            TYPED.then_some(!self.remote.hosts.is_empty() || !self.local.hosts.is_empty())
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let build = release();
    let keys: &[&[&str]] = &[
        &["remote"],
        &["remote", "hosts"],
        &["remote", "name"],
        &["local"],
        &["local", "hosts"],
        &["local", "jobs"],
    ];
    let label = |trusted: &bool| if *trusted { "trusted" } else { "untrusted" };
    let unchecked =
        || sample(Info::new(&build).config(Loader::<Profile<false>>::new(dir.path()), keys, label));
    let typed =
        || sample(Info::new(&build).config(Loader::<Profile<true>>::new(dir.path()), keys, label));
    let args = ["sample", "info", "--config", "PRIVATE.toml", "-vv"];
    let json_args = [&args[..], &["--json"]].concat();
    let alias = [&args[..], &["--format=json"]].concat();
    for (input, omitted) in [
        ("[local.hosts]", true),
        ("[remote]\nname = 'PRIVATE_OTHER'", false),
    ] {
        fs::write(dir.path().join("PRIVATE.toml"), input).unwrap();
        let (out, err) = capture(unchecked(), &args, 2);
        assert!(out.is_empty() && err.contains("config.omissions"));
        let error = capture(unchecked(), &json_args, 2);
        assert_eq!(error, capture(unchecked(), &alias, 2));
        let doc: Value = serde_json::from_str(&error.0).unwrap();
        assert!(error.1.is_empty() && doc["error"]["code"] == "config.omissions");

        let (out, err) = capture(typed(), &args, 0);
        assert!(err.is_empty());
        assert_eq!(out.contains("omitted"), omitted);
        let json = capture(typed(), &json_args, 0);
        assert_eq!(json, capture(typed(), &alias, 0));
        let doc: Value = serde_json::from_str(&json.0).unwrap();
        assert!(json.1.is_empty());
        assert_eq!(doc["data"]["config"]["omitted"], omitted);
    }
}

#[test]
fn report_requires_a_typed_answer_for_ambiguous_flattened_defaults() {
    #[derive(Default, PartialEq, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
    #[serde(default)]
    struct Server {
        jobs: u32,
        hosts: BTreeMap<String, String>,
        #[serde(flatten)]
        extra: BTreeMap<String, String>,
    }

    fn server() -> Server {
        Server {
            jobs: 1,
            ..Server::default()
        }
    }

    fn skip_server(value: &Server) -> bool {
        value == &server()
    }

    #[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
    struct Profile<const TYPED: bool> {
        #[serde(default = "server", skip_serializing_if = "skip_server")]
        server: Server,
    }

    impl<const TYPED: bool> Config for Profile<TYPED> {
        const FILES: &'static [&'static str] = Settings::FILES;
        const ENV: &'static str = Settings::ENV;
        const XDG_DIR: &'static str = Settings::XDG_DIR;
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
        fn has_hidden_map_entries(&self) -> Option<bool> {
            TYPED.then_some(!self.server.hosts.is_empty() || !self.server.extra.is_empty())
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let build = release();
    let keys: &[&[&str]] = &[&["server"], &["server", "jobs"], &["server", "hosts"]];
    let label = |trusted: &bool| if *trusted { "trusted" } else { "untrusted" };
    let inferred =
        || sample(Info::new(&build).config(Loader::<Profile<false>>::new(dir.path()), keys, label));
    let typed =
        || sample(Info::new(&build).config(Loader::<Profile<true>>::new(dir.path()), keys, label));
    let args = ["sample", "info", "-vv"];
    let json_args = [&args[..], &["--json"]].concat();
    let alias = [&args[..], &["--format=json"]].concat();
    let (out, err) = capture(inferred(), &args, 2);
    assert!(out.is_empty() && err.contains("config.omissions"));
    let error = capture(inferred(), &json_args, 2);
    assert_eq!(error, capture(inferred(), &alias, 2));
    let doc: Value = serde_json::from_str(&error.0).unwrap();
    assert!(error.1.is_empty() && doc["error"]["code"] == "config.omissions");

    let (out, err) = capture(typed(), &args, 0);
    assert!(err.is_empty() && !out.contains("omitted"));
    let json = capture(typed(), &json_args, 0);
    assert_eq!(json, capture(typed(), &alias, 0));
    let doc: Value = serde_json::from_str(&json.0).unwrap();
    assert!(json.1.is_empty());
    assert_eq!(doc["data"]["config"]["omitted"], false);
}

fn empty_server(server: &Option<Server>) -> bool {
    server
        .as_ref()
        .is_some_and(|s| s.threads == 0 && s.profile.is_empty())
}

impl Config for Settings {
    const FILES: &'static [&'static str] = &["sample.toml"];
    const ENV: &'static str = "SAMPLE_CONFIG";
    const XDG_DIR: &'static str = "sample";
    type Trust = bool;
    fn trust(&self, source: Source, file: Option<&Path>, key: &[String]) -> bool {
        if matches!(
            key.first().map(String::as_str),
            Some("server" | "sparse" | "nested")
        ) {
            return (key[1..] == ["threads"] || key == ["nested", "zone"])
                && source == Source::Default
                && file.is_none();
        }
        source == Source::Default || key == ["hosts"]
    }
    fn valid(&self) -> bool {
        true
    }
    fn starter() -> Self {
        Self::default()
    }
}

#[test]
fn config_uses_public_schema_order_and_parent_trust_without_values_or_paths() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("PRIVATE.toml");
    let bytes = "zone = 'PRIVATE_ZONE'\nPRIVATE_KEY = 'PRIVATE_TOKEN'\n[hosts]\nPRIVATE_HOST = 'PRIVATE_ADDR'";
    fs::write(&file, bytes).unwrap();
    let build = release();
    let app = || {
        sample(Info::new(&build).config(
            Loader::<Settings>::new(dir.path()),
            &[&["zone"], &["jobs"], &["hosts"]],
            |trusted| if *trusted { "trusted" } else { "untrusted" },
        ))
    };
    let args = ["sample", "info", "--config", "PRIVATE.toml", "-vv"];
    let (out, err) = capture(app(), &[&args[..], &["--json"]].concat(), 0);
    assert!(err.is_empty());
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        doc["data"]["config"],
        json!({"keys":[
        {"key":"zone","source":"flag","trust":"untrusted"},
        {"key":"jobs","source":"default","trust":"trusted"},
        {"key":"hosts","source":"flag","trust":"trusted"}
    ],"omitted":true})
    );
    let (human, err) = capture(app(), &args, 0);
    assert!(err.is_empty());
    assert!(
        human.contains("zone: flag (untrusted)\njobs: default (trusted)\nhosts: flag (trusted)\n")
    );
    assert!(human.contains("omitted"));
    assert_eq!(fs::read_to_string(&file).unwrap(), bytes);
    let (out, _) = capture(app(), &["sample", "info", "--json"], 0);
    let doc: Value = serde_json::from_str(&out).unwrap();
    let keys = doc["data"]["config"]["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 3);
    assert!(
        keys.iter()
            .all(|key| key["source"] == "default" && key["trust"] == "trusted")
    );
}

#[test]
fn optional_section_uses_the_declared_childs_trust_even_when_absent() {
    let dir = tempfile::tempdir().unwrap();
    let build = release();
    let app = || {
        sample(Info::new(&build).config(
            Loader::<Settings>::new(dir.path()),
            &[&["server", "threads"]],
            |trusted| if *trusted { "trusted" } else { "untrusted" },
        ))
    };
    for (contents, source, trust) in [
        (None, "default", "trusted"),
        (Some(""), "default", "trusted"),
        (
            Some("[server]\nPRIVATE_PROFILE = 'PRIVATE'"),
            "default",
            "trusted",
        ),
        (Some("[server]\nthreads = 3"), "flag", "untrusted"),
    ] {
        let mut args = vec!["sample", "info", "-vv"];
        if let Some(text) = contents {
            fs::write(dir.path().join("PRIVATE.toml"), text).unwrap();
            args.push("--config=PRIVATE.toml");
        }
        let (human, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        assert!(human.contains(&format!("server.threads: {source} ({trust})\n")));
        args.push("--json");
        let (out, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            doc["data"]["config"],
            json!({"keys":[{"key":"server.threads","source":source,"trust":trust}],"omitted":true})
        );
    }
}

#[test]
fn named_child_of_absent_section_with_flattened_sibling() {
    let dir = tempfile::tempdir().unwrap();
    let build = release();
    let app = || {
        sample(Info::new(&build).config(
            Loader::<Settings>::new(dir.path()),
            &[&["nested", "threads"]],
            |trusted| if *trusted { "trusted" } else { "untrusted" },
        ))
    };
    for (input, source, trust) in [
        ("", "default", "trusted"),
        ("[nested]\nzone = 'PRIVATE'", "default", "trusted"),
        ("[nested]\nthreads = 0", "flag", "untrusted"),
        ("[nested]\nthreads = 3", "flag", "untrusted"),
    ] {
        fs::write(dir.path().join("PRIVATE.toml"), input).unwrap();
        let args = ["sample", "info", "--config=PRIVATE.toml", "-vv"];
        let (human, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        assert!(human.contains(&format!("nested.threads: {source} ({trust})\n")));
        let (out, err) = capture(app(), &[&args[..], &["--json"]].concat(), 0);
        assert!(err.is_empty());
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            doc["data"]["config"],
            json!({"keys":[{"key":"nested.threads","source":source,"trust":trust}],"omitted":true})
        );
    }
}

#[test]
fn flattened_child_has_its_own_origin_even_under_an_absent_section() {
    let dir = tempfile::tempdir().unwrap();
    let build = release();
    let app = || {
        sample(Info::new(&build).config(
            Loader::<Settings>::new(dir.path()),
            &[&["nested", "zone"]],
            |trusted| if *trusted { "trusted" } else { "untrusted" },
        ))
    };
    for (input, source, trust) in [
        (None, "default", "trusted"),
        (Some(""), "default", "trusted"),
        (Some("[nested]"), "default", "trusted"),
        (Some("[nested]\nlabel = 'PRIVATE'"), "default", "trusted"),
        (Some("[nested]\nzone = ''"), "flag", "untrusted"),
        (Some("[nested]\nzone = 'PRIVATE'"), "flag", "untrusted"),
    ] {
        let mut args = vec!["sample", "info", "-vv"];
        if let Some(text) = input {
            fs::write(dir.path().join("PRIVATE.toml"), text).unwrap();
            args.push("--config=PRIVATE.toml");
        }
        let (human, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        assert!(human.contains(&format!("nested.zone: {source} ({trust})\n")));
        args.push("--json");
        let (out, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            doc["data"]["config"],
            json!({"keys":[{"key":"nested.zone","source":source,"trust":trust}],"omitted":true})
        );
    }
}

#[test]
fn skipped_flattened_fields_use_input_presence_at_the_root_and_in_sections() {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Settings>::new(dir.path());
    let file = dir.path().join("PRIVATE.json");
    let keys: &[&[&str]] = &[
        &["zone"],
        &["region"],
        &["nested", "zone"],
        &["nested", "region"],
    ];
    for (input, supplied) in [
        (
            r#"{"zone":"","region":null,"nested":{}}"#,
            [true, true, false, false],
        ),
        (
            r#"{"nested":{"zone":"","region":null}}"#,
            [false, false, true, true],
        ),
    ] {
        fs::write(&file, input).unwrap();
        let loaded = loader.load_with_parents(Some(&file), keys).unwrap();
        for (key, present) in keys.iter().zip(supplied) {
            let origin = loaded.origin(key).unwrap();
            assert_eq!(origin.file.as_ref(), present.then_some(&file));
            assert_eq!(
                origin.source,
                if present {
                    Source::Flag
                } else {
                    Source::Default
                }
            );
            assert_eq!(origin.trust, !present && *key != ["nested", "region"]);
        }
    }
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Service<E = String> {
    endpoint: E,
    #[serde(flatten)]
    common: Common,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
enum Protocol {
    #[default]
    Local,
    Remote,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Address {
    protocol: Protocol,
    port: u16,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Gateway {
    address: Address,
    active: bool,
    peers: Vec<String>,
    service: Option<Service>,
    #[serde(flatten)]
    common: Common,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Mixed {
    single_first: Option<OneFirst<ports::Server>>,
    list_first: Option<ManyFirst<ports::Server>>,
    #[serde(skip_serializing_if = "skip_fallback")]
    entries: Option<Entries>,
    #[serde(skip_serializing_if = "skip_singleton")]
    workers: Option<Workers>,
    #[serde(skip_serializing_if = "skip_endpoint")]
    one: Option<OneFirst<Endpoint>>,
    #[serde(skip_serializing_if = "skip_endpoints")]
    many: Option<ManyFirst<Endpoint>>,
    #[serde(skip_serializing_if = "skip_one")]
    one_first: Option<OneFirst>,
    #[serde(skip_serializing_if = "skip_many")]
    many_first: Option<ManyFirst>,
    socket: Option<Service<std::net::SocketAddr>>,
    pair: Option<Service<(String, u16)>>,
    gateway: Option<Gateway>,
    #[serde(default)]
    jobs: u32,
    service: Option<Service>,
    nested: Option<MixedSection>,
    #[serde(flatten)]
    shared: Shared,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct MixedSection {
    worker: Option<Box<MixedSection>>,
    #[serde(flatten)]
    common: Common,
    #[serde(flatten)]
    extras: BTreeMap<String, String>,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Shared {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<(u32, String)>,
    #[serde(default)]
    pools: BTreeMap<String, Server>,
    cluster: Option<MixedSection>,
    #[serde(skip_serializing_if = "empty_server")]
    server: Option<Server>,
}

impl Config for Mixed {
    const FILES: &'static [&'static str] = Settings::FILES;
    const ENV: &'static str = Settings::ENV;
    const XDG_DIR: &'static str = Settings::XDG_DIR;
    type Trust = bool;

    fn trust(&self, source: Source, file: Option<&Path>, key: &[String]) -> bool {
        (key == ["one_first", "threads"]
            || key == ["many_first", "threads"]
            || key == ["one", "limits", "threads"]
            || key == ["many", "limits", "threads"]
            || key == ["workers", "limits", "threads"]
            || key == ["server", "threads"]
            || key == ["service", "zone"]
            || key == ["pair", "zone"]
            || key == ["socket", "zone"]
            || key == ["gateway", "zone"]
            || key == ["gateway", "service", "zone"]
            || key == ["cluster", "zone"]
            || key == ["nested", "zone"]
            || key == ["nested", "worker", "zone"])
            && source == Source::Default
            && file.is_none()
    }

    fn valid(&self) -> bool {
        true
    }

    fn starter() -> Self {
        Self::default()
    }
}

fn check_mixed(keys: &'static [&'static [&'static str]; 2], cases: &[(Value, [bool; 2])]) {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Mixed>::new(dir.path());
    let build = release();
    let app = || {
        sample(
            Info::new(&build).config(Loader::<Mixed>::new(dir.path()), keys, |trusted| {
                if *trusted { "trusted" } else { "untrusted" }
            }),
        )
    };
    let check = |file: Option<&str>, supplied: &[bool]| {
        let mut args = vec!["sample", "info", "-vv"];
        if let Some(name) = file {
            loader.validate(Some(Path::new(name))).unwrap();
            args.extend(["--config", name]);
        }
        let (human, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        let mut expected = Vec::new();
        for (path, &present) in keys.iter().zip(supplied) {
            let key = path.join(".");
            let source = if present { "flag" } else { "default" };
            let trust = if present || path.len() == 1 {
                "untrusted"
            } else {
                "trusted"
            };
            assert!(human.contains(&format!("{key}: {source} ({trust})\n")));
            expected.push(json!({"key":key, "source":source, "trust":trust}));
        }
        let json = capture(app(), &[&args[..], &["--json"]].concat(), 0);
        assert_eq!(
            json,
            capture(app(), &[&args[..], &["--format", "json"]].concat(), 0)
        );
        let (out, err) = json;
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert!(err.is_empty());
        assert_eq!(doc["data"]["config"]["keys"], json!(expected));
    };
    check(None, &[false, false]);
    loader.init(None).unwrap();
    check(Some("sample.toml"), &[false, false]);
    fs::write(dir.path().join("PRIVATE.toml"), "").unwrap();
    check(Some("PRIVATE.toml"), &[false, false]);
    for (input, present) in cases {
        for name in ["PRIVATE.json", "PRIVATE.yaml"] {
            fs::write(dir.path().join(name), input.to_string()).unwrap();
            check(Some(name), present);
        }
    }
}

#[test]
fn flattened_fields_beside_a_catch_all_keep_their_own_origins() {
    check_mixed(
        &[&["nested", "zone"], &["nested", "worker", "zone"]],
        &[
            (json!({"nested":null}), [false, false]),
            (
                json!({"nested":{"":"PRIVATE","zone\u{0}":"PRIVATE","worker":{}}}),
                [false, false],
            ),
            (
                json!({"nested":{"zone":"","PRIVATE":"PRIVATE"}}),
                [true, false],
            ),
            (
                json!({"nested":{"worker":{"zone":"","PRIVATE":"PRIVATE"}}}),
                [false, true],
            ),
            (
                json!({"nested":{"zone":"PRIVATE","worker":{"zone":"PRIVATE"}}}),
                [true, true],
            ),
        ],
    );
    let dir = tempfile::tempdir().unwrap();
    let keys: &[&[&str]] = &[
        &["nested", "unknown"],
        &["cluster", "unknown"],
        &["service", "unknown"],
        &["gateway", "service", "unknown"],
        &["server", "unknown"],
        &["pools", "unknown", "threads"],
    ];
    let loaded = Loader::<Mixed>::new(dir.path())
        .load_with_parents(None, keys)
        .unwrap();
    for key in keys {
        assert!(loaded.origin(key).is_none(), "{key:?}");
    }
}

#[test]
fn absent_service_does_not_require_a_private_endpoint_to_identify_its_zone() {
    check_mixed(
        &[&["service"], &["service", "zone"]],
        &[
            (json!({"service":null}), [true, false]),
            (json!({"service":{"endpoint":"PRIVATE"}}), [true, false]),
            (
                json!({"service":{"endpoint":"PRIVATE","zone":""}}),
                [true, true],
            ),
        ],
    );
}

#[test]
fn required_pair_does_not_hide_flattened_zone() {
    check_mixed(
        &[&["pair"], &["pair", "zone"]],
        &[
            (json!({"pair":null}), [true, false]),
            (json!({"pair":{"endpoint":["PRIVATE",80]}}), [true, false]),
            (
                json!({"pair":{"endpoint":["PRIVATE",80],"zone":""}}),
                [true, true],
            ),
        ],
    );
}

#[test]
fn required_socket_does_not_hide_flattened_zone() {
    check_mixed(
        &[&["socket"], &["socket", "zone"]],
        &[
            (json!({"socket":null}), [true, false]),
            (json!({"socket":{"endpoint":"127.0.0.1:80"}}), [true, false]),
            (
                json!({"socket":{"endpoint":"127.0.0.1:80","zone":""}}),
                [true, true],
            ),
        ],
    );
}

#[test]
fn required_siblings_at_multiple_depths_do_not_hide_public_fields() {
    check_mixed(
        &[&["gateway", "zone"], &["gateway", "service", "zone"]],
        &[
            (json!({"gateway":null}), [false, false]),
            (
                json!({"gateway":{"address":{"protocol":"Local","port":80},"active":true,"peers":[],"zone":""}}),
                [true, false],
            ),
        ],
    );
}

#[test]
fn flattened_ancestor_keeps_parent_and_child_origins_separate() {
    check_mixed(
        &[&["server"], &["server", "threads"]],
        &[
            (json!({"server":null}), [true, false]),
            (json!({"server":{}}), [true, false]),
            (
                json!({"server":{"PRIVATE_PROFILE":"PRIVATE"}}),
                [true, false],
            ),
            (json!({"server":{"threads":0}}), [true, true]),
        ],
    );
}

#[test]
fn flattened_ancestor_and_catch_all_can_be_combined() {
    check_mixed(
        &[&["cluster"], &["cluster", "zone"]],
        &[
            (json!({"cluster":{"PRIVATE":"PRIVATE"}}), [true, false]),
            (json!({"cluster":{"zone":""}}), [true, true]),
        ],
    );
}

#[test]
fn ignored_names_and_flattened_maps_do_not_declare_fields() {
    let dir = tempfile::tempdir().unwrap();
    let build = release();
    let file = dir.path().join("PRIVATE.toml");
    fs::write(
        &file,
        "PRIVATE = ''\n[nested]\nPRIVATE = ''\n[extras]\nPRIVATE = ''",
    )
    .unwrap();
    let check = |keys| {
        let app = || {
            sample(Info::new(&build).config(
                Loader::<Settings>::new(dir.path()),
                keys,
                |_| "trusted",
            ))
        };
        let args = ["sample", "info", "--config=PRIVATE.toml", "-vv"];
        let (out, err) = capture(app(), &args, 2);
        assert!(out.is_empty() && err.contains("info.config"));
        let (out, err) = capture(app(), &[&args[..], &["--json"]].concat(), 2);
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert!(err.is_empty() && doc["error"]["code"] == "info.config");
    };
    check(&[&["PRIVATE"]]);
    check(&[&["nested", "PRIVATE"]]);
    check(&[&["extras", "unknown"]]);
    check(&[&["extras", "PRIVATE"]]);
    for input in ["[nested]", "[nested.hosts]\nPRIVATE_HOST = 'PRIVATE'"] {
        fs::write(&file, input).unwrap();
        check(&[&["nested", "hosts", "PRIVATE_HOST"]]);
    }
}

#[test]
fn typed_leaves_under_flatten_use_their_serialized_names_at_any_depth() {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Settings>::new(dir.path());
    for name in [
        "threads", "dry-run", "label", "ratio", "limit", "weight", "hosts", "zone", "region",
        "capacity", "metadata",
    ] {
        let path = ["nested", "worker", name];
        let loaded = loader.load_with_parents(None, &[&path]).unwrap();
        let origin = loaded.origin(&path).unwrap_or_else(|| panic!("{path:?}"));
        assert_eq!(origin.source, Source::Default);
        assert!(origin.file.is_none());
        assert!(!origin.trust);
    }
}

#[test]
fn repeated_sections_keep_the_original_file_and_trust_at_each_depth() {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Settings>::new(dir.path());
    let file = dir.path().join("PRIVATE.json");
    let keys: &[&[&str]] = &[
        &["nested", "zone"],
        &["nested", "worker", "zone"],
        &["nested", "worker", "worker", "zone"],
    ];
    for (input, supplied) in [
        (r#"{"nested":null}"#, 0),
        (r#"{"nested":{"zone":"PRIVATE","worker":null}}"#, 1),
        (r#"{"nested":{"zone":"","worker":{"zone":""}}}"#, 2),
    ] {
        fs::write(&file, input).unwrap();
        let loaded = loader.load_with_parents(Some(&file), keys).unwrap();
        for (index, key) in keys.iter().enumerate() {
            let origin = loaded.origin(key).unwrap();
            if index < supplied {
                assert_eq!(origin.source, Source::Flag);
                assert_eq!(origin.file.as_ref(), Some(&file));
                assert!(!origin.trust);
            } else {
                assert_eq!(origin.source, Source::Default);
                assert!(origin.file.is_none());
                assert_eq!(origin.trust, index == 0);
            }
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), input);
    }
}

#[test]
fn explicit_null_keeps_the_file_source_only_for_the_parent() {
    let dir = tempfile::tempdir().unwrap();
    let build = release();
    let app = || {
        sample(Info::new(&build).config(
            Loader::<Settings>::new(dir.path()),
            &[&["server"], &["server", "threads"]],
            |trusted| if *trusted { "trusted" } else { "untrusted" },
        ))
    };
    let defaults = serde_json::to_string(&Settings::default()).unwrap();
    let serialized: Value = serde_json::from_str(&defaults).unwrap();
    assert_eq!(serialized.get("server"), Some(&Value::Null));
    assert!(serialized.get("sparse").is_none());
    for (name, text) in [
        ("PRIVATE.json", defaults.as_str()),
        ("PRIVATE.yaml", "server: null"),
        ("PRIVATE.yaml", "server:"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        let args = ["sample", "info", "--config", name, "-vv"];
        let (human, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        assert!(human.contains("server: flag (untrusted)\nserver.threads: default (trusted)\n"));
        let (out, err) = capture(app(), &[&args[..], &["--json"]].concat(), 0);
        assert!(err.is_empty());
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            doc["data"]["config"],
            json!({"keys":[
                {"key":"server","source":"flag","trust":"untrusted"},
                {"key":"server.threads","source":"default","trust":"trusted"}
            ],"omitted":true})
        );
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }
}

#[test]
fn skipped_section_preserves_parent_and_child_provenance_independently() {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Settings>::new(dir.path());
    let build = release();
    let app = || {
        sample(Info::new(&build).config(
            Loader::<Settings>::new(dir.path()),
            &[&["sparse"], &["sparse", "threads"]],
            |trusted| if *trusted { "trusted" } else { "untrusted" },
        ))
    };
    let check = |file: Option<&str>, parent: &str, child: &str, trust: &str| {
        let mut args = vec!["sample", "info", "-vv"];
        if let Some(name) = file {
            args.extend(["--config", name]);
        }
        let (human, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        assert!(human.contains(&format!(
            "sparse: {parent} (untrusted)\nsparse.threads: {child} ({trust})\n"
        )));
        args.push("--json");
        let (out, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            doc["data"]["config"],
            json!({"keys":[
                {"key":"sparse","source":parent,"trust":"untrusted"},
                {"key":"sparse.threads","source":child,"trust":trust}
            ],"omitted":true})
        );
    };
    check(None, "default", "default", "trusted");
    let starter = loader.init(None).unwrap();
    let validated = loader.validate(Some(&starter)).unwrap();
    assert!(validated.value.sparse.is_none() && validated.value.server.is_none());
    let loaded = loader
        .load_with_parents(Some(&starter), &[&["server", "threads"]])
        .unwrap();
    let child = loaded.origin(&["server", "threads"]).unwrap();
    assert_eq!(child.source, Source::Default);
    assert!(child.trust && child.file.is_none());
    check(Some("sample.toml"), "default", "default", "trusted");

    for (name, text) in [
        ("PRIVATE.json", r#"{"sparse":null}"#),
        ("PRIVATE.yaml", "sparse: null"),
        ("PRIVATE.yaml", "sparse:"),
        ("PRIVATE.toml", "[sparse]\nPRIVATE_PROFILE = 'PRIVATE'"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        check(Some(name), "flag", "default", "trusted");
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }
    fs::write(dir.path().join("PRIVATE.toml"), "[sparse]\nthreads = 0").unwrap();
    check(Some("PRIVATE.toml"), "flag", "flag", "untrusted");
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(untagged)]
enum Threads {
    Number(u32),
    Mode(String),
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct FlexibleServer {
    threads: Threads,
    profile: String,
}

fn empty_flexible(server: &Option<FlexibleServer>) -> bool {
    server
        .as_ref()
        .is_some_and(|s| matches!(s.threads, Threads::Number(0)) && s.profile.is_empty())
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Options {
    #[serde(skip_serializing_if = "empty_flexible")]
    server: Option<FlexibleServer>,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Flexible {
    #[serde(default)]
    jobs: u32,
    #[serde(flatten)]
    options: Options,
}

impl Config for Flexible {
    const FILES: &'static [&'static str] = Settings::FILES;
    const ENV: &'static str = Settings::ENV;
    const XDG_DIR: &'static str = Settings::XDG_DIR;
    type Trust = bool;

    fn trust(&self, source: Source, file: Option<&Path>, key: &[String]) -> bool {
        key == ["server", "threads"] && source == Source::Default && file.is_none()
    }

    fn valid(&self) -> bool {
        true
    }
    fn starter() -> Self {
        Self::default()
    }
}

#[test]
fn untagged_threads_preserve_named_origins() {
    check_threads(&[&["server", "threads"]]);
}

#[test]
fn untagged_threads_cannot_hide_positional_input() {
    check_threads(&[&["jobs"]]);
}

fn check_threads(keys: &'static [&'static [&'static str]]) {
    check_server::<Flexible>(
        keys,
        &[
            "server: {threads: 0, profile: ''}",
            "server: {threads: auto, profile: ''}",
            "server: {threads: 7, profile: ''}",
        ],
    );
}

#[test]
fn skipped_defaults_cannot_hide_indexed_input() {
    check_indexed::<Settings>(&[&["server", "threads"]]);
}

#[test]
fn flattened_server_cannot_hide_indexed_input() {
    check_indexed::<Mixed>(&[&["jobs"]]);
    check_indexed::<Mixed>(&[&["server", "threads"]]);
}

fn check_indexed<C: Config<Trust = bool> + 'static>(keys: &'static [&'static [&'static str]]) {
    check_server::<C>(keys, &["server: {threads: 0}", "server: {threads: 7}"]);
}

fn check_server<C: Config<Trust = bool> + 'static>(
    keys: &'static [&'static [&'static str]],
    valid: &[&str],
) {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<C>::new(dir.path());
    let file = dir.path().join("PRIVATE.yaml");
    let build = release();
    let app = || {
        sample(
            Info::new(&build).config(Loader::<C>::new(dir.path()), keys, |trusted| {
                if *trusted { "trusted" } else { "untrusted" }
            }),
        )
    };
    let args = ["sample", "info", "--config=PRIVATE.yaml", "-vv"];
    let json_args = [&args[..], &["--json"]].concat();
    let alias = [&args[..], &["--format", "json"]].concat();
    for input in valid {
        fs::write(&file, input).unwrap();
        loader.load(Some(&file)).unwrap();
        loader.validate(Some(&file)).unwrap();
        let (key, source) = if keys[0] == ["jobs"] {
            ("jobs", "default")
        } else {
            ("server.threads", "flag")
        };
        let (out, err) = capture(app(), &args, 0);
        assert!(err.is_empty() && out.contains(&format!("{key}: {source} (untrusted)")));
        let json = capture(app(), &json_args, 0);
        assert_eq!(json, capture(app(), &alias, 0));
        let (out, err) = json;
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert!(err.is_empty());
        assert_eq!(
            doc["data"]["config"]["keys"],
            json!([{"key":key,"source":source,"trust":"untrusted"}])
        );
    }
    for input in [
        "server: {0: 0}",
        "server: {0: 0, 1: ''}",
        r#"server: [0, ""]"#,
        "server: {0: 7}",
        r#"server: [7, "PRIVATE"]"#,
    ] {
        fs::write(&file, input).unwrap();
        let (out, err) = capture(app(), &args, 2);
        assert!(out.is_empty() && err.contains("config.invalid"));
        let json = capture(app(), &json_args, 2);
        assert_eq!(json, capture(app(), &alias, 2));
        let (out, err) = json;
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert!(err.is_empty() && doc.get("data").is_none());
        assert_eq!(doc["error"]["code"], "config.invalid");
        let error = loader.validate(Some(&file)).err().unwrap();
        assert_eq!(error.code, "config.invalid");
        assert_eq!(loader.load(Some(&file)).err().unwrap(), error);
    }
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(untagged)]
enum OneFirst<T = Server> {
    One(T),
    Many(Vec<T>),
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(untagged)]
enum ManyFirst<T = Server> {
    Many(Vec<T>),
    Counts(Vec<u32>),
    Names(Vec<String>),
    Pair(String, u32),
    Label(String),
    One(T),
}

#[path = "../../zunder-config/examples/sample/config.rs"]
mod ports;

#[test]
fn server_lists_accept_integral_ports_by_value() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("PRIVATE.json");
    let loader = Loader::<Mixed>::new(dir.path());
    let build = release();
    const SINGLE: &[&[&str]] = &[&["single_first"]];
    const LIST: &[&[&str]] = &[&["list_first"]];
    for public in [SINGLE, LIST] {
        let name = public[0][0];
        let app = || {
            sample(
                Info::new(&build).config(Loader::<Mixed>::new(dir.path()), public, |trusted| {
                    if *trusted { "trusted" } else { "untrusted" }
                }),
            )
        };
        let args = ["sample", "info", "--config=PRIVATE.json", "-vv"];
        for (port, valid) in [
            ("81", true),
            ("81.0", true),
            ("8.1e1", true),
            ("81.5", false),
            ("81.000001", false),
            ("65536.0", false),
        ] {
            let item = format!(r#"{{"port":{port}}}"#);
            let direct = serde_json::from_str::<ports::Sample>(&format!(r#"{{"server":{item}}}"#));
            assert_eq!(direct.is_ok(), valid);
            for (input, key) in [
                (item.clone(), &[name, "port"][..]),
                (format!("[{item}]"), &[name, "0", "port"][..]),
            ] {
                let doc = format!(r#"{{"{name}":{input}}}"#);
                fs::write(&path, &doc).unwrap();
                assert_eq!(serde_json::from_str::<Mixed>(&doc).is_ok(), valid);
                if !valid {
                    check_invalid_collection(&path, public);
                    continue;
                }
                for result in [loader.load(Some(&path)), loader.validate(Some(&path))] {
                    let loaded = result.unwrap_or_else(|e| panic!("{doc}: {e:?}"));
                    let origin = loaded.origin(key).unwrap();
                    assert_eq!(origin.source, Source::Flag);
                    assert_eq!(origin.file.as_deref(), Some(path.as_path()));
                }
                let (out, err) = capture(app(), &args, 0);
                assert!(err.is_empty() && out.contains(&format!("{name}: flag (untrusted)")));
                let json = capture(app(), &[&args[..], &["--json"]].concat(), 0);
                assert_eq!(
                    json,
                    capture(app(), &[&args[..], &["--format", "json"]].concat(), 0)
                );
                let doc: Value = serde_json::from_str(&json.0).unwrap();
                assert!(json.1.is_empty());
                assert_eq!(
                    doc["data"]["config"]["keys"],
                    json!([{"key":name,"source":"flag","trust":"untrusted"}])
                );
            }
        }
    }
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Endpoint {
    limits: Limits,
}

#[derive(Default, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Limits {
    threads: u32,
}

fn skip_endpoint(value: &Option<OneFirst<Endpoint>>) -> bool {
    matches!(value, Some(OneFirst::One(e)) if e.limits.threads == 0)
}

fn skip_endpoints(value: &Option<ManyFirst<Endpoint>>) -> bool {
    matches!(value, Some(ManyFirst::One(e)) if e.limits.threads == 0)
}

#[test]
fn nested_collection_items_require_named_fields() {
    check_endpoints("one", &[&["one", "limits", "threads"]]);
    check_endpoints("many", &[&["many", "limits", "threads"]]);
}

fn check_endpoints(name: &str, public: &'static [&'static [&'static str]]) {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Mixed>::new(dir.path());
    for file in ["PRIVATE.json", "PRIVATE.yaml", "PRIVATE.toml"] {
        let path = dir.path().join(file);
        let document = |json: &str, toml: &str| {
            if file.ends_with(".toml") {
                format!("{name} = {toml}")
            } else {
                format!(r#"{{"{name}":{json}}}"#)
            }
        };
        for (json, toml) in [
            (r#"[{"threads":0}]"#, "[{threads=0}]"),
            (r#"[{"threads":7}]"#, "[{threads=7}]"),
            (r#"[{"limits":{"wrong":0}}]"#, "[{limits={wrong=0}}]"),
            (
                r#"[{"limits":{"threads":0,"other":0}}]"#,
                "[{limits={threads=0,other=0}}]",
            ),
        ] {
            fs::write(&path, document(json, toml)).unwrap();
            check_invalid_collection(&path, public);
        }
        let named = document(r#"{"limits":{"threads":0}}"#, "{limits={threads=0}}");
        fs::write(&path, named).unwrap();
        loader.validate(Some(&path)).unwrap();
        let loaded = loader.load_with_parents(Some(&path), public).unwrap();
        let origin = loaded.origin(public[0]).unwrap();
        assert_eq!(origin.source, Source::Flag);
        assert!(!origin.trust);
        let list = document(r#"[{"limits":{"threads":0}}]"#, "[{limits={threads=0}}]");
        fs::write(&path, list).unwrap();
        loader.validate(Some(&path)).unwrap();
        let loaded = loader.load(Some(&path)).unwrap();
        let origin = loaded.origin(&[name, "0", "limits", "threads"]).unwrap();
        assert_eq!(origin.source, Source::Flag);
    }
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(untagged)]
enum Entries {
    List(Vec<Entry>),
    Flat(Vec<FlatEntry>),
    Fallback(Batch),
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Batch {
    data: BTreeMap<String, Value>,
}

fn skip_fallback(entries: &Option<Entries>) -> bool {
    matches!(entries, Some(Entries::Fallback(_)))
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct FlatEntry {
    #[serde(flatten)]
    budget: Budget,
    tag: String,
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Entry {
    limits: Budget,
    #[serde(flatten)]
    tags: BTreeMap<String, String>,
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
enum Budget {
    Threads { threads: u32 },
    Hosts { hosts: BTreeMap<String, String> },
}

#[test]
fn nested_items_must_match_one_complete_alternative() {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Mixed>::new(dir.path());
    let path = dir.path().join("PRIVATE.yaml");
    for item in [
        "{}",
        "{threads: 0}",
        "{tag: PRIVATE}",
        "{threads: 0, tag: {}}",
        "{limits: {}}",
        "{limits: {wrong: 0}}",
        "{limits: {threads: 0, hosts: {}}}",
        "{limits: {threads: {}}}",
        "{limits: {hosts: {PRIVATE: 1}}}",
        "{limits: {threads: 0}, tag: {}}",
    ] {
        fs::write(&path, format!("entries: [{item}]")).unwrap();
        check_invalid_collection(&path, &[&["entries"]]);
    }
    fs::write(
        &path,
        "entries: [{limits: {threads: 0}, tag: PRIVATE}, {limits: {hosts: {PRIVATE: local}}}]",
    )
    .unwrap();
    loader.validate(Some(&path)).unwrap();
    let loaded = loader.load(Some(&path)).unwrap();
    assert!(matches!(loaded.value.entries, Some(Entries::List(_))));
    fs::write(
        &path,
        "entries: [{threads: 0, tag: PRIVATE}, {hosts: {PRIVATE: local}, tag: local}]",
    )
    .unwrap();
    let loaded = loader.load(Some(&path)).unwrap();
    assert!(matches!(loaded.value.entries, Some(Entries::Flat(_))));
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[serde(untagged)]
enum Workers {
    List(Vec<Worker>),
    Singleton(Endpoint),
}

#[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
struct Worker {
    threads: u8,
}

fn skip_singleton(workers: &Option<Workers>) -> bool {
    matches!(workers, Some(Workers::Singleton(_)))
}

#[test]
fn invalid_list_items_cannot_select_a_hidden_positional_struct() {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Mixed>::new(dir.path());
    const PUBLIC: &[&[&str]] = &[&["workers", "limits", "threads"]];
    for file in ["PRIVATE.toml", "PRIVATE.yaml", "PRIVATE.json"] {
        let path = dir.path().join(file);
        let write = |toml: &str, json: &str| {
            fs::write(&path, if file.ends_with(".toml") { toml } else { json }).unwrap();
        };
        write(
            "workers = [{threads=255}]",
            r#"{"workers":[{"threads":255}]}"#,
        );
        let valid = loader.validate(Some(&path)).unwrap();
        assert!(matches!(valid.value.workers, Some(Workers::List(_))));
        assert_eq!(
            valid.origin(&["workers", "0", "threads"]).unwrap().source,
            Source::Flag
        );
        write(
            "workers = {limits={threads=256}}",
            r#"{"workers":{"limits":{"threads":256}}}"#,
        );
        let named = loader.load_with_parents(Some(&path), PUBLIC).unwrap();
        let origin = named.origin(PUBLIC[0]).unwrap();
        assert_eq!(origin.source, Source::Flag);
        assert!(!origin.trust);
        // 256 fits the singleton's u32 field, but cannot be a u8 list item.
        write(
            "workers = [{threads=256}]",
            r#"{"workers":[{"threads":256}]}"#,
        );
        check_invalid_collection(&path, PUBLIC);
        for n in ["-1", "4294967296", "1.0"] {
            write(
                &format!("entries = [{{limits={{threads={n}}}}}]"),
                &format!(r#"{{"entries":[{{"limits":{{"threads":{n}}}}}]}}"#),
            );
            check_invalid_collection(&path, &[&["entries", "data"]]);
        }
    }
}

fn skip_one(value: &Option<OneFirst>) -> bool {
    matches!(value, Some(OneFirst::One(s)) if s.threads == 0 && s.profile.is_empty())
}

fn skip_many(value: &Option<ManyFirst>) -> bool {
    matches!(value, Some(ManyFirst::One(s)) if s.threads == 0 && s.profile.is_empty())
}

#[test]
fn one_or_many_requires_named_servers_in_either_variant_order() {
    check_collection("one_first", &[&["one_first", "threads"]]);
    check_collection("many_first", &[&["many_first", "threads"]]);
}

#[test]
fn collection_alternatives_accept_their_own_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Mixed>::new(dir.path());
    let file = dir.path().join("PRIVATE.yaml");
    for input in ["[1, 2]", "['a', 'b']", "['a', 2]", "local"] {
        fs::write(&file, format!("many_first: {input}")).unwrap();
        loader.validate(Some(&file)).unwrap();
    }
}

fn check_collection(name: &str, public: &'static [&'static [&'static str]]) {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Mixed>::new(dir.path());
    for file in ["PRIVATE.json", "PRIVATE.yaml"] {
        let path = dir.path().join(file);
        for input in [
            json!({"threads":0}),
            json!([{"threads":0}, {"threads":7}]),
            json!([]),
        ] {
            fs::write(&path, json!({name:input}).to_string()).unwrap();
            loader.validate(Some(&path)).unwrap();
            let loaded = loader.load_with_parents(Some(&path), public).unwrap();
            if input.is_object() {
                let origin = loaded.origin(public[0]).unwrap();
                assert_eq!(origin.source, Source::Flag);
                assert!(!origin.trust);
            }
        }
        for input in [json!([0, ""]), json!([7, "PRIVATE"]), json!([[0, ""]])] {
            fs::write(&path, json!({name:input}).to_string()).unwrap();
            check_invalid_collection(&path, public);
        }
    }
}

fn check_invalid_collection(path: &Path, public: &'static [&'static [&'static str]]) {
    let dir = path.parent().unwrap();
    let loader = Loader::<Mixed>::new(dir);
    let build = release();
    let flag = format!("--config={}", path.file_name().unwrap().to_str().unwrap());
    let args = ["sample", "info", &flag, "-vv"];
    let error = loader.load(Some(path)).err().unwrap();
    assert_eq!(error.code, "config.invalid");
    assert_eq!(loader.validate(Some(path)).err().unwrap(), error);
    const JOBS: &[&[&str]] = &[&["jobs"]];
    for keys in [public, JOBS] {
        let app = || {
            sample(
                Info::new(&build).config(Loader::<Mixed>::new(dir), keys, |trusted| {
                    if *trusted { "trusted" } else { "untrusted" }
                }),
            )
        };
        let (out, err) = capture(app(), &args, 2);
        assert!(out.is_empty() && err.contains("config.invalid"));
        let json = capture(app(), &[&args[..], &["--json"]].concat(), 2);
        assert_eq!(
            json,
            capture(app(), &[&args[..], &["--format=json"]].concat(), 2)
        );
        let doc: Value = serde_json::from_str(&json.0).unwrap();
        assert_eq!(doc["error"]["code"], "config.invalid");
        assert!(json.1.is_empty() && doc.get("data").is_none());
    }
}

#[test]
fn flattened_collections_keep_their_shape() {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Mixed>::new(dir.path());
    let file = dir.path().join("PRIVATE.yaml");
    for input in ["groups: []", "groups: [[0, ''], [7, PRIVATE]]"] {
        fs::write(&file, input).unwrap();
        loader.validate(Some(&file)).unwrap();
        let loaded = loader
            .load_with_parents(Some(&file), &[&["groups"]])
            .unwrap();
        assert_eq!(loaded.origin(&["groups"]).unwrap().source, Source::Flag);
    }
}

#[test]
fn present_service_requires_its_private_endpoint() {
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Mixed>::new(dir.path());
    let file = dir.path().join("PRIVATE.yaml");
    for text in [
        "service: { zone: PRIVATE }",
        "socket: { zone: PRIVATE }",
        "socket: { endpoint: PRIVATE }",
        "pair: { zone: PRIVATE }",
        "pair: { endpoint: [PRIVATE] }",
    ] {
        fs::write(&file, text).unwrap();
        assert_eq!(
            loader.validate(Some(&file)).err().unwrap().code,
            "config.invalid"
        );
        assert_eq!(
            loader.load(Some(&file)).err().unwrap().code,
            "config.invalid"
        );
        let build = release();
        let app = || {
            sample(Info::new(&build).config(
                Loader::<Mixed>::new(dir.path()),
                &[&["service", "zone"]],
                |_| "untrusted",
            ))
        };
        let args = ["sample", "info", "--config=PRIVATE.yaml", "-vv"];
        let (out, err) = capture(app(), &args, 2);
        assert!(out.is_empty() && err.contains("config.invalid"));
        let (out, err) = capture(app(), &[&args[..], &["--json"]].concat(), 2);
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert!(err.is_empty() && doc["error"]["code"] == "config.invalid");
    }
}

#[test]
fn unknown_schema_paths_still_fail() {
    let dir = tempfile::tempdir().unwrap();
    let build = release();
    let check = |keys| {
        let app = sample(Info::new(&build).config(
            Loader::<Settings>::new(dir.path()),
            keys,
            |_| "trusted",
        ));
        let (out, err) = capture(app, &["sample", "info"], 2);
        assert!(out.is_empty() && err.contains("info.config"));
    };
    check(&[&[]]);
    check(&[&["unknown"]]);
    check(&[&["unknown", "threads"]]);
    check(&[&["jobs", "threads"]]);
    check(&[&["server", "unknown"]]);
    check(&[&["sparse", "unknown"]]);
    check(&[&["hosts", "unknown"]]);
    check(&[&["nested", "unknown"]]);
    check(&[&["nested", "dry_run"]]);
    check(&[&["nested", "hosts", "PRIVATE_HOST"]]);
    check(&[&["nested", "worker", "unknown"]]);
    check(&[&["nested", "worker", "zone", "unknown"]]);
    check(&[&["nested", "threads", "unknown"]]);
    check(&[&["nested", "worker", "hosts", "unknown"]]);
}

#[test]
fn extension_cannot_replace_common_fields_and_only_its_failure_is_optional() {
    let build = release();
    let app = || {
        sample(Info::new(&build).extension(|| {
            Ok::<_, ()>(serde_json::Map::from_iter([
                ("templateCount".into(), json!(42)),
                ("version".into(), json!("custom")),
                ("ok".into(), json!(false)),
            ]))
        }))
    };
    let (out, err) = capture(app(), &["sample", "info", "--json"], 0);
    assert!(err.is_empty());
    assert!(out.starts_with("{\"command\":\"info\",\"data\":{"));
    assert!(out.ends_with("},\"ok\":true,\"schemaVersion\":1}\n"));
    assert_eq!(
        out,
        capture(app(), &["sample", "--format", "json", "info"], 0).0
    );
    let doc: Value = serde_json::from_str(&out).unwrap();
    let data = &doc["data"];
    assert_eq!(data["tool"], "sample");
    assert_eq!(data["version"], "1.0.0");
    assert_eq!(data["build"], "1.0.0");
    assert!(data.get("templateCount").is_none());
    assert_eq!(
        data["extension"]["data"],
        json!({"templateCount":42,"version":"custom","ok":false})
    );
    let (human, err) = capture(app(), &["sample", "info", "--output-schema=legacy"], 0);
    assert!(human.contains("templateCount: 42"));
    assert!(err.is_empty());

    let dev = BuildIdentity::parse_development("2.0.0-dev.42+abcdef0").unwrap();
    let other = || {
        App::new("other", "2.0.0", |_: Tool, _| panic!())
            .info(Info::new(&dev).extension(|| Err("PRIVATE extension failure")))
    };
    let (out, err) = capture(other(), &["other", "info", "--json", "-v"], 0);
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["data"]["tool"], "other");
    assert_eq!(doc["data"]["build"], "2.0.0-dev.42+abcdef0");
    let extension = &doc["data"]["extension"];
    assert_eq!(extension["available"], false);
    assert_eq!(extension["error"]["code"], "info.extension_unavailable");
    assert!(err.is_empty());
    let (human, err) = capture(other(), &["other", "info", "--verbose"], 0);
    assert!(human.contains("2.0.0-dev.42+abcdef0"));
    assert!(human.contains("info.extension_unavailable"));
    assert!(err.is_empty());
}

#[test]
fn rejects_bad_selections_before_inspecting_optional_data() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("PRIVATE.toml");
    fs::write(dir.path().join("sample.toml"), "jobs = 7").unwrap();
    let build = release();
    let app = || {
        sample(
            Info::new(&build)
                .config(
                    Loader::<Settings>::new(dir.path()),
                    &[&["jobs"]],
                    |_| "local",
                )
                .extension(|| -> Result<_, ()> { panic!("optional inspection ran") }),
        )
    };
    for code in ["config.read", "config.invalid"] {
        let args = ["sample", "info", "--config=PRIVATE.toml", "-vv"];
        let (out, err) = capture(app(), &args, 2);
        assert!(out.is_empty() && err.contains(code));
        let (out, err) = capture(app(), &[&args[..], &["--json"]].concat(), 2);
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["ok"], false);
        assert_eq!(doc["error"]["code"], code);
        assert!(doc.get("data").is_none() && err.is_empty());
        fs::write(&file, "jobs = 'PRIVATE_VALUE'").unwrap();
    }
    let (out, err) = capture(
        app(),
        &["sample", "--json", "info", "--output-schema=legacy"],
        2,
    );
    assert!(out.is_empty() && err.contains("legacy"));
    assert!(capture(app(), &["sample", "--help"], 0).0.contains("info"));
    for command in ["doctor", "validate"] {
        assert_eq!(
            capture(app(), &["sample", command], 0),
            (format!("{command}\n"), String::new())
        );
    }
    #[derive(Subcommand)]
    enum Custom {
        Info,
    }
    let custom = || {
        App::new("other", "1.0.0", |_: Custom, _| {
            Outcome::Success("own".into())
        })
    };
    assert_eq!(capture(custom(), &["other", "info"], 0).0, "own");
    let (out, err) = capture(custom().info(Info::new(&build)), &["other", "info"], 2);
    assert!(out.is_empty() && err.contains("info"));
}

#[test]
fn a_failed_write_preserves_the_prefix_without_replaying_or_leaking() {
    #[derive(Default)]
    struct Partial(Vec<u8>);
    impl std::io::Write for Partial {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if !self.0.is_empty() {
                return Err(std::io::Error::other("PRIVATE path"));
            }
            self.0.extend_from_slice(&buf[..10]);
            Ok(10)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            panic!("flushed incomplete output")
        }
    }
    let mut out = Partial::default();
    let mut err = vec![];
    let status = sample(Info::new(&release())).run_from(
        ["sample", "info", "--json", "--verbose"],
        &mut out,
        &mut err,
    );
    assert_eq!(status, ExitCode::from(2));
    assert_eq!(out.0, br#"{"command""#);
    let err = String::from_utf8(err).unwrap();
    assert!(err.contains("output.write") && !err.contains("PRIVATE"));
}

#[test]
fn no_update_inputs_cannot_establish_ownership_or_currency() {
    let (out, err) = capture(
        sample(Info::new(&release())),
        &["sample", "info", "--json"],
        0,
    );
    assert!(err.is_empty());
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["data"]["install"], "unknown");
    assert_eq!(doc["data"].get("lastCheck"), Some(&Value::Null));
}

#[cfg(feature = "update")]
mod updates {
    use super::*;
    use std::{cell::Cell, io::Cursor, time::Instant};
    use zunder::update::*;

    const INTERACTIVE: Notice = Notice {
        human: true,
        stdout_tty: true,
        stderr_tty: true,
        ci: false,
        offline: false,
        opt_out: false,
    };
    struct Lookup<'a>(&'a Cell<u32>);
    impl Transport for Lookup<'_> {
        type Body = Cursor<Vec<u8>>;
        fn get(&mut self, _: &str, _: Instant) -> Result<Response<Self::Body>, Error> {
            self.0.set(self.0.get() + 1);
            if self.0.get() != 1 {
                return Err(Error::Timeout);
            }
            Ok(Response::Ok {
                body: Cursor::new(br#"{"tag_name":"v2.0.0"}"#.to_vec()),
                length: None,
            })
        }
    }

    fn product(name: &str) -> Product {
        Product::new(
            &format!("kirchDev/{name}"),
            name,
            "x86_64-unknown-linux-musl",
            "v",
        )
        .unwrap()
    }

    fn snapshot(dir: &Path) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
        fs::read_dir(dir)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let bytes = fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect()
    }

    #[test]
    fn offline_even_with_interactive_notices_and_a_failed_refresh() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let build = release();
        let p = product("sample");
        let calls = Cell::new(0);
        let run = |now, args: &[&str]| {
            let mut notices = Vec::new();
            let app = App::new("sample", "1.0.0", |_: Tool, _| {
                Client::new(&p, Lookup(&calls)).notice(
                    cache,
                    now,
                    INTERACTIVE,
                    build.version(),
                    &mut notices,
                );
                Outcome::Success(String::new())
            })
            .info(Info::new(&build).updates(&p, cache, None));
            let (out, err) = capture(app, args, 0);
            assert!(err.is_empty());
            (out, notices)
        };
        let info = ["sample", "info"];
        assert!(run(1, &info).0.contains("Last check: unavailable"));
        assert!(snapshot(cache).is_empty());
        assert_eq!(calls.get(), 0);
        assert!(!run(10, &["sample", "doctor"]).1.is_empty());
        let before = snapshot(cache);
        let (human, notices) = run(11, &info);
        assert!(notices.is_empty() && !human.contains("is available"));
        assert!(human.contains("Last check: 2.0.0 at 10 (newer)"));
        assert_eq!(run(86411, &info).0, human);
        assert_eq!(calls.get(), 1);
        assert_eq!(snapshot(cache), before);
        run(86411, &["sample", "validate"]);
        let failed = snapshot(cache);
        let (out, notices) = run(200000, &["sample", "info", "--json"]);
        assert!(notices.is_empty());
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            doc["data"]["lastCheck"],
            json!({"version":"2.0.0","checkedAt":10,"comparison":"newer"})
        );
        assert_eq!(snapshot(cache), failed);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn readers_see_only_complete_checks_for_the_selected_product() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path();
        let p = product("sample");
        let other = product("other");
        let build = release();
        let calls = Cell::new(0);
        Client::new(&p, Lookup(&calls)).notice(
            cache,
            10,
            INTERACTIVE,
            build.version(),
            std::io::sink(),
        );
        let file = snapshot(cache)
            .into_keys()
            .find(|f| f.extension().is_none())
            .unwrap();
        let read = |name, product| {
            let app = App::new(name, "1.0.0", |_: Tool, _| panic!())
                .info(Info::new(&build).updates(product, cache, None));
            let (out, err) = capture(app, &[name, "info", "--json"], 0);
            assert!(err.is_empty());
            let doc: Value = serde_json::from_str(&out).unwrap();
            doc["data"]["lastCheck"].clone()
        };
        for incomplete in [
            r#"{"attempt":99}"#,
            r#"{"valid":[10,"2.0.0"]}"#,
            r#"{"attempt":9,"valid":[10,"2.0.0"]}"#,
            r#"{"attempt":10,"valid":[10,"PRIVATE"]}"#,
            r#"{"attempt":10,"valid":[10,"#,
        ] {
            fs::write(&file, incomplete).unwrap();
            let before = snapshot(cache);
            assert!(read("sample", &p).is_null());
            assert_eq!(snapshot(cache), before);
        }
        let records = [
            (
                r#"{"attempt":11,"valid":[11,"1.0.0"]}"#,
                json!({"checkedAt":11,"version":"1.0.0","comparison":"same"}),
            ),
            (
                r#"{"attempt":22,"valid":[22,"0.9.0"]}"#,
                json!({"checkedAt":22,"version":"0.9.0","comparison":"older"}),
            ),
        ];
        for (record, expected) in &records {
            fs::write(&file, record).unwrap();
            assert_eq!(read("sample", &p), *expected);
        }
        let barrier = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    barrier.wait();
                    for _ in 0..32 {
                        let check = read("sample", &p);
                        assert!(check.is_null() || records.iter().any(|(_, v)| v == &check));
                        assert!(read("other", &other).is_null());
                    }
                });
            }
            barrier.wait();
            for (record, _) in records.iter().cycle().take(128) {
                let staged = tempfile::NamedTempFile::new_in(cache).unwrap();
                fs::write(staged.path(), record).unwrap();
                staged.persist(&file).unwrap();
            }
        });
        assert_eq!(snapshot(cache).len(), 2);
        assert_eq!(fs::read_to_string(&file).unwrap(), records[1].0);
    }

    #[cfg(unix)]
    #[test]
    fn local_ownership_evidence_is_never_an_update_or_repair() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let build = release();
        let p = product("sample");
        let bin = dir.join("sample");
        fs::write(&bin, "local").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        let install = Installation::new(dir, build.clone(), b"local").unwrap();
        let check = |owner, expected| {
            let before = snapshot(dir);
            let app = sample(Info::new(&build).updates(&p, dir, Some((&install, owner))));
            let (out, err) = capture(app, &["sample", "info", "--json"], 0);
            assert!(err.is_empty());
            let doc: Value = serde_json::from_str(&out).unwrap();
            assert_eq!(doc["data"]["install"], expected);
            assert_eq!(snapshot(dir), before);
        };
        check(Ownership::Managed, "managed");
        check(Ownership::Unmanaged, "receiptless");
        check(Ownership::Conflict, "conflict");
        check(Ownership::Unknown, "unknown");
        fs::write(dir.join(".sample.updating"), "PRIVATE journal").unwrap();
        check(Ownership::Unmanaged, "interrupted");
    }
}

#[test]
fn report_formats_are_fixed_but_custom_info_can_register_more() {
    let build = release();
    let report = || Info::new(&build).extension(|| -> Result<_, ()> { panic!("dispatched") });
    let custom = || {
        App::new("sample", "1.0.0", |_: Tool, _| panic!())
            .builtin(zunder::Builtin::Info, |_, globals| {
                Outcome::Success(globals.format.clone())
            })
            .format("info", "summary")
    };
    for args in [
        ["sample", "info", "--format=summary"],
        ["sample", "--format=summary", "info"],
    ] {
        let argv = args.map(String::from);
        custom().check_args(&argv).unwrap();
        assert_eq!(
            capture(custom(), &args, 0),
            ("summary".into(), String::new())
        );
        for app in [
            sample(report()).format("info", "summary"),
            App::new("sample", "1.0.0", |_: Tool, _| panic!())
                .format("info", "summary")
                .info(report()),
        ] {
            let error = app.check_args(&argv).unwrap_err();
            assert!(error.contains("Unsupported command format"));
            let (out, err) = capture(app, &args, 2);
            assert!(out.is_empty() && err.contains("Unsupported command format"));
        }
    }
}

#[test]
fn extension_escapes_foreign_fields_only_in_human_output() {
    let build = release();
    let name = "zone\u{7f}\u{9b}\u{2028}\u{202e}";
    let value = json!({"title":name,"labels":[name],"nested":{name:1}});
    let fields = serde_json::Map::from_iter([(name.into(), value.clone())]);
    let color = zunder::BrandColor([1, 2, 3], 12);
    let app = || {
        sample(Info::new(&build).extension(|| Ok::<_, ()>(fields.clone()))).palette(
            zunder::Palette {
                accent: color,
                info: color,
                success: color,
                warning: color,
                error: color,
            },
        )
    };
    for choice in ["always", "never"] {
        let args = ["sample", "info", "--color", choice];
        let (human, err) = capture(app(), &args, 0);
        assert!(err.is_empty());
        assert_eq!(human.matches(&zunder_term::sanitize(name)).count(), 4);
        let json = capture(app(), &[&args[..], &["--json"]].concat(), 0);
        assert_eq!(
            json,
            capture(app(), &[&args[..], &["--format=json"]].concat(), 0)
        );
        let doc: Value = serde_json::from_str(&json.0).unwrap();
        assert_eq!(doc["data"]["extension"]["data"][name], value);
        assert!(json.1.is_empty());
    }
}
