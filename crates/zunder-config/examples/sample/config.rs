use serde::{Deserialize, Serialize};
use zunder_config::{Config, Source};

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Default, Deserialize, Serialize, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Sample {
    pub server: Server,
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Deserialize, Serialize, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    #[cfg_attr(feature = "schema", schemars(range(min = 1, max = 65535)))]
    pub port: u16,
    pub token: Option<String>,
    pub hosts: Vec<String>,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            port: 8080,
            token: None,
            hosts: vec!["localhost".into()],
        }
    }
}

impl Config for Sample {
    const FILES: &'static [&'static str] = &["sample.toml", "sample.yaml", "sample.json"];
    const ENV: &'static str = "SAMPLE_CONFIG";
    const XDG_DIR: &'static str = "sample";

    fn valid(&self) -> bool {
        self.server.port != 0
    }

    type Trust = bool;
    fn trust(&self, source: Source, _: Option<&std::path::Path>, key: &[String]) -> bool {
        source == Source::Default || (key == ["server", "port"] && source != Source::AboveRoot)
    }

    fn starter() -> Self {
        Self::default()
    }
}
