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
    #[serde(deserialize_with = "deserialize_port")]
    pub port: u16,
    pub token: Option<String>,
    pub hosts: Vec<String>,
}

// JSON Schema treats 81 and 81.0 as the same integer. Every u16 is
// exactly representable as f64, so require a lossless round trip.
fn deserialize_port<'de, D: serde::Deserializer<'de>>(input: D) -> Result<u16, D::Error> {
    let number = f64::deserialize(input)?;
    let port = number as u16;
    if f64::from(port) != number {
        return Err(serde::de::Error::custom("expected a 16-bit port"));
    }
    Ok(port)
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
