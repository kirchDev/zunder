use super::{PLATFORMS, Pack, Stage};
use crate::{plan, product::Product};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Error},
};

pub(super) struct Npm {
    common: Value,
    source: Value,
    license: Option<String>,
    readme: Option<String>,
}

impl Pack {
    pub(super) fn npm(&self, p: &Product) -> io::Result<Npm> {
        let read = |path| plan::read(&self.project, path).map(|file| file.map(|v| v.text));
        let source: Value =
            serde_json::from_str(&read("package.json")?.unwrap_or_else(|| "{}".into()))?;
        if source.get("version").is_some_and(|v| v != &self.version) {
            return Err(Error::other("package.json version mismatch"));
        }
        let mut common = json!({"version":self.version,"repository":{"type":"git","url":format!("git+https://github.com/{}.git",p.repository)},"files":["bin"]});
        for key in ["license", "description", "homepage", "author", "bugs"] {
            if let Some(value) = source.get(key) {
                common[key] = value.clone()
            }
        }
        if p.bin == "bumpthis" {
            common["license"] = json!("MIT");
            common["description"] =
                json!("Predicts and explains the next release version from Conventional Commits.");
        }
        if p.bin == "gitignore-sync" {
            common["publishConfig"] = json!({"access":"public","provenance":true});
            common["files"] = json!(["bin", "LICENSE", "README.md"]);
        }
        Ok(Npm {
            common,
            source,
            license: read("LICENSE")?,
            readme: read("README.md")?,
        })
    }
}
impl Npm {
    fn package(
        &self,
        stage: &mut Stage,
        dir: &str,
        manifest: Value,
        readme: Option<&str>,
    ) -> io::Result<()> {
        if let Some(text) = &self.license {
            stage.write(&format!("npm/{dir}/LICENSE"), text, 0o644)?
        }
        if let Some(text) = readme {
            stage.write(&format!("npm/{dir}/README.md"), text, 0o644)?
        }
        stage.write(
            &format!("npm/{dir}/package.json"),
            serde_json::to_vec_pretty(&manifest)?,
            0o644,
        )
    }
    pub(super) fn native(
        &self,
        stage: &mut Stage,
        p: &Product,
        name: &str,
        os: &str,
        cpu: &str,
    ) -> io::Result<()> {
        let mut manifest = self.common.clone();
        let dir = format!("{os}-{cpu}");
        manifest["name"] = json!(name);
        manifest["os"] = json!([os]);
        manifest["cpu"] = json!([cpu]);
        manifest["preferUnplugged"] = json!(true);
        let readme = (p.bin == "gitignore-sync").then(|| {
            manifest["description"] = json!(format!("The {} binary for {dir}.", p.bin));
            format!(
                "# {name}\n\nInstall {} to select this binary automatically.\n",
                p.npm
            )
        });
        self.package(stage, &dir, manifest, readme.as_deref())
    }
    pub(super) fn launcher(
        &self,
        stage: &mut Stage,
        p: &Product,
        deps: BTreeMap<String, &String>,
    ) -> io::Result<()> {
        let mut manifest = self.common.clone();
        manifest["name"] = json!(p.npm);
        manifest["optionalDependencies"] = json!(deps);
        let file = format!("bin/{}.mjs", p.bin);
        let mut aliases = json!({});
        aliases[&p.bin] = json!(file);
        if p.bin == "gitignore-sync" {
            aliases["gis"] = json!(file);
            manifest["engines"] = json!({"node":">=18"});
            manifest["type"] = json!("module");
            if let Some(words) = self.source.get("keywords") {
                manifest["keywords"] = words.clone()
            }
        }
        manifest["bin"] = aliases;
        let hint = if p.bin == "bumpthis" {
            String::new()
        } else {
            format!("{}_NPM_BIN", p.env)
        };
        let supported: Vec<_> = PLATFORMS
            .iter()
            .filter(|(_, os, _)| p.bin != "gitignore-sync" || *os != "win32")
            .map(|(_, os, cpu)| format!("{os}-{cpu}"))
            .collect();
        let launcher = include_str!("../../templates/launcher.mjs.in")
            .replace("@bin@", &p.bin)
            .replace("@hint@", &hint)
            .replace("@supported@", &serde_json::to_string(&supported)?);
        stage.write(&format!("npm/launcher/{file}"), launcher, 0o755)?;
        self.package(stage, "launcher", manifest, self.readme.as_deref())
    }
}
