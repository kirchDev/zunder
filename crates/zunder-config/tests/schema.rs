#![cfg(feature = "schema")]

#[path = "../examples/sample/config.rs"]
mod config;
use config::Sample;
use serde_json::{Value, json};
use zunder_config::{Loader, schema};

#[test]
fn the_checked_in_schema_tracks_the_tool_type() {
    let checked: Value =
        serde_json::from_str(include_str!("../examples/sample/schema.json")).unwrap();
    let generated = serde_json::to_value(schema::<Sample>()).unwrap();
    assert_eq!(generated, checked);
    let mut stale = checked;
    stale["$defs"]["Server"]["properties"]["port"]["type"] = json!("string");
    assert_ne!(generated, stale);
}

#[test]
fn schema_and_loader_agree_on_nested_fields() {
    let schema = serde_json::to_value(schema::<Sample>()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Sample>::new(dir.path());
    for (fields, valid) in [
        (json!({}), true),
        (json!({"port": 81, "hosts": ["localhost"]}), true),
        (json!({"port": "81"}), false),
        (json!({"port": 0}), false),
        (json!({"port": 65536}), false),
        (json!({"hosts": [true]}), false),
        (json!({"unknown": 42}), false),
    ] {
        let doc = json!({"server":fields});
        assert_eq!(validator.is_valid(&doc), valid, "{doc}");
        let file = dir.path().join("sample.toml");
        std::fs::write(&file, toml::to_string(&doc).unwrap()).unwrap();
        assert_eq!(loader.validate(None).is_ok(), valid, "{doc}");
        #[cfg(feature = "yaml")]
        {
            let path = dir.path().join("explicit.yaml");
            std::fs::write(&path, doc.to_string()).unwrap();
            assert_eq!(loader.load(Some(&path)).is_ok(), valid, "{doc}");
        }
        #[cfg(feature = "json")]
        {
            let path = dir.path().join("explicit.json");
            std::fs::write(&path, doc.to_string()).unwrap();
            assert_eq!(loader.load(Some(&path)).is_ok(), valid, "{doc}");
        }
    }
}

#[cfg(feature = "json")]
#[test]
fn json_ports_match_the_schema_by_value() {
    let schema = serde_json::to_value(schema::<Sample>()).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let loader = Loader::<Sample>::new(dir.path());
    let path = dir.path().join("sample.json");
    for (number, expected) in [
        ("81.0", Some(81)),
        ("1.0", Some(1)),
        ("6.5535e4", Some(65535)),
        ("81.5", None),
        ("0.0", None),
        ("-1.0", None),
        ("65536.0", None),
        (r#""81.0""#, None),
        ("true", None),
    ] {
        let doc = format!(r#"{{"server":{{"port":{number}}}}}"#);
        let parsed: Value = serde_json::from_str(&doc).unwrap();
        assert_eq!(validator.is_valid(&parsed), expected.is_some(), "{doc}");
        std::fs::write(&path, &doc).unwrap();
        for result in [loader.load(None), loader.validate(None)] {
            assert_eq!(result.ok().map(|v| v.value.server.port), expected, "{doc}");
        }
    }
}
