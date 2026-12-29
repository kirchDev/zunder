//! Single-file configuration with tool-defined defaults, validation and trust.

#![forbid(unsafe_code)]

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value as Json;
use serde_value::Value;
use std::collections::BTreeMap;
use std::fs;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use zunder_diagnostic::{Diagnostic, Location};

/// Use matching Serde field names for reading and writing. Defaults belong on
/// the type so that omitted fields and the empty document behave identically.
pub trait Config: DeserializeOwned + Serialize + schemars::JsonSchema {
    /// Recognized basenames, with the starter TOML name first.
    const FILES: &'static [&'static str];
    const ENV: &'static str;
    const XDG_DIR: &'static str;
    /// Opt in only to preserve a shipped search rule.
    const SEARCH_ABOVE_ROOT: bool = false;

    type Trust;
    fn trust(&self, source: Source, file: Option<&Path>, key: &[String]) -> Self::Trust;
    fn valid(&self) -> bool;
    /// Construct a public example without reading live settings or secrets.
    fn starter() -> Self;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Flag,
    Environment,
    Ancestor,
    Xdg,
    AboveRoot,
    Default,
}

#[derive(Debug)]
pub struct Origin<T> {
    pub source: Source,
    pub file: Option<PathBuf>,
    pub trust: T,
}

pub struct Loaded<C: Config> {
    pub value: C,
    /// Each segment is a field name, map key or decimal sequence index.
    pub origins: BTreeMap<Vec<String>, Origin<C::Trust>>,
}

impl<C: Config> Loaded<C> {
    pub fn origin(&self, key: &[&str]) -> Option<&Origin<C::Trust>> {
        self.origins
            .get(&key.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    fn record(
        &mut self,
        value: &Value,
        raw: Option<&Value>,
        path: &mut Vec<String>,
        source: Source,
        file: Option<&Path>,
        parents: &[&[&str]],
    ) -> Result<(), ()> {
        // A custom deserializer can also produce a map from another shape.
        if matches!(value, Value::Map(_)) && raw.is_some_and(|input| !named_fields(input)) {
            return Err(());
        }
        let container = match value {
            Value::Option(Some(inner)) | Value::Newtype(inner) => {
                return self.record(inner, raw, path, source, file, parents);
            }
            Value::Map(map) if !map.is_empty() => {
                for (key, child) in map {
                    let Value::String(name) = key else {
                        return Err(());
                    };
                    let input = match raw {
                        Some(Value::Map(fields)) => fields.get(key),
                        _ => None,
                    };
                    path.push(name.clone());
                    self.record(child, input, path, source, file, parents)?;
                    path.pop();
                }
                true
            }
            Value::Seq(items) if !items.is_empty() => {
                for (i, child) in items.iter().enumerate() {
                    let input = match raw {
                        Some(Value::Seq(values)) => values.get(i),
                        _ => None,
                    };
                    path.push(i.to_string());
                    self.record(child, input, path, source, file, parents)?;
                    path.pop();
                }
                true
            }
            _ => false,
        };
        if !container || parents.iter().any(|key| path.as_slice() == *key) {
            let (source, file) = if raw.is_some() {
                (source, file)
            } else {
                (Source::Default, None)
            };
            self.record_origin(path.clone(), source, file);
        }
        Ok(())
    }

    fn record_origin(&mut self, path: Vec<String>, source: Source, file: Option<&Path>) {
        let trust = self.value.trust(source, file, &path);
        self.origins.insert(
            path,
            Origin {
                source,
                file: file.map(Path::to_owned),
                trust,
            },
        );
    }
}

pub struct Loader<C> {
    cwd: PathBuf,
    env: Option<PathBuf>,
    xdg: Option<PathBuf>,
    config: PhantomData<C>,
}

impl<C: Config> Loader<C> {
    pub fn new(cwd: &Path) -> Self {
        Self {
            cwd: cwd.to_owned(),
            config: PhantomData,
            env: None,
            xdg: None,
        }
    }

    /// Pass a snapshot of the tool environment, e.g. |key| std::env::var_os(key).
    pub fn with_env(mut self, read: impl Fn(&str) -> Option<std::ffi::OsString>) -> Self {
        self.env = read(C::ENV).map(PathBuf::from);
        self.xdg = read("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                read("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(".config"))
            })
            .map(|dir| dir.join(C::XDG_DIR));
        self
    }

    fn discover(&self, flag: Option<&Path>) -> Result<Option<(Source, PathBuf)>, Diagnostic> {
        if let Some(path) = flag {
            return Ok(Some((Source::Flag, self.cwd.join(path))));
        }
        if let Some(path) = &self.env {
            return Ok(Some((Source::Environment, self.cwd.join(path))));
        }
        let cwd = self
            .cwd
            .canonicalize()
            .map_err(|_| inspect_error(&self.cwd))?;
        let mut source = Source::Ancestor;
        for dir in cwd.ancestors() {
            if let Some(path) = candidate::<C>(dir)? {
                return Ok(Some((source, path)));
            }
            if present(&dir.join(".git"))? {
                if !C::SEARCH_ABOVE_ROOT {
                    break;
                }
                source = Source::AboveRoot;
            }
        }
        if let Some(dir) = &self.xdg {
            return Ok(candidate::<C>(dir)?.map(|p| (Source::Xdg, p)));
        }
        Ok(None)
    }

    pub fn load(&self, flag: Option<&Path>) -> Result<Loaded<C>, Diagnostic> {
        self.load_with_parents(flag, &[])
    }

    /// Also assess the selected containers themselves. A map's source and trust
    /// cannot be inferred from its children, which can include defaults.
    /// Requested paths must follow declared properties, even for populated maps.
    pub fn load_with_parents(
        &self,
        flag: Option<&Path>,
        parents: &[&[&str]],
    ) -> Result<Loaded<C>, Diagnostic> {
        match self.discover(flag)? {
            Some((source, path)) => Self::read(source, &path, parents),
            None => decode("", Source::Default, None, parents),
        }
    }

    pub fn validate(&self, flag: Option<&Path>) -> Result<Loaded<C>, Diagnostic> {
        let (source, path) = self.discover(flag)?.ok_or_else(missing)?;
        Self::read(source, &path, &[])
    }

    fn read(source: Source, path: &Path, parents: &[&[&str]]) -> Result<Loaded<C>, Diagnostic> {
        let error = || {
            Diagnostic::new(
                "config.read",
                "Cannot read configuration",
                "Choose a readable, regular UTF-8 file.",
            )
            .at(Location::File(path.display().to_string()))
        };
        // Opening a FIFO can block even before the first read.
        if !fs::metadata(path).is_ok_and(|m| m.is_file()) {
            return Err(error());
        }
        let mut file = fs::File::open(path).map_err(|_| error())?;
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err(error());
        }
        let mut text = String::new();
        std::io::Read::read_to_string(&mut file, &mut text).map_err(|_| error())?;
        decode(&text, source, Some(path), parents)
    }
}

fn decode<C: Config>(
    text: &str,
    source: Source,
    file: Option<&Path>,
    parents: &[&[&str]],
) -> Result<Loaded<C>, Diagnostic> {
    // Parser errors can contain the entire input, including credentials.
    let error = || {
        let diag = Diagnostic::new(
            "config.invalid",
            "Invalid configuration",
            "Check the file and its field types.",
        );
        match file {
            Some(path) => diag.at(Location::File(path.display().to_string())),
            None => Diagnostic::new(
                "config.defaults",
                "Invalid tool defaults",
                "Specify a configuration file.",
            ),
        }
    };
    // Presence cannot be inferred by comparing the result with the defaults.
    // Resolve YAML scalars before asking Serde for a type. Otherwise the
    // YAML decoder can accept a boolean where the schema requires a string.
    let ext = file.and_then(Path::extension).and_then(|s| s.to_str());
    let raw: Value = match (file, ext) {
        #[cfg(feature = "json")]
        (_, Some("json")) => serde_json::from_str(text).map_err(|_| error())?,
        #[cfg(feature = "yaml")]
        (_, Some("yaml" | "yml")) => serde_saphyr::from_str(text).map_err(|_| error())?,
        #[cfg(not(feature = "json"))]
        (Some(path), Some("json")) => return Err(unavailable(path)),
        #[cfg(not(feature = "yaml"))]
        (Some(path), Some("yaml" | "yml")) => return Err(unavailable(path)),
        _ => toml::from_str(text).map_err(|_| error())?,
    };
    let schema = schemars::schema_for!(C);
    let shape = Shape::new(schema.as_value(), [schema.as_value()]);
    shape.check(&raw).map_err(|_| error())?;
    let value: C = raw.clone().deserialize_into().map_err(|_| error())?;
    if !value.valid() {
        return Err(error());
    }
    let effective = serde_value::to_value(&value).map_err(|_| error())?;
    let mut loaded = Loaded {
        value,
        origins: BTreeMap::new(),
    };
    loaded
        .record(
            &effective,
            Some(&raw),
            &mut Vec::new(),
            source,
            file,
            parents,
        )
        .map_err(|_| error())?;
    // A skip_serializing_if field or a child of None can be missing from
    // the serialized value. Only recover paths declared by the input type.
    for &key in parents {
        let path: Vec<_> = key.iter().map(|name| name.to_string()).collect();
        if !shape.declares(key) {
            // A runtime map entry may have an origin but is never a static key.
            loaded.origins.remove(&path);
            continue;
        }
        if loaded.origins.contains_key(&path) {
            continue;
        }
        if has_field(&raw, key) {
            loaded.record_origin(path, source, file);
        } else {
            loaded.record_origin(path, Source::Default, None);
        }
    }
    Ok(loaded)
}

// Positional structs and numeric field indices have no named source path.
fn named_fields(input: &Value) -> bool {
    matches!(input, Value::Map(fields) if fields.keys().all(|k| matches!(k, Value::String(_))))
}

// Serde buffers flattened input before decoding it. Follow the input schema
// independently of which fields survive serialization or which keys are public.
struct Shape<'a> {
    root: &'a Json,
    nodes: Vec<&'a Json>,
}

impl<'a> Shape<'a> {
    fn new(root: &'a Json, nodes: impl IntoIterator<Item = &'a Json>) -> Self {
        let mut shape = Self {
            root,
            nodes: Vec::new(),
        };
        for node in nodes {
            shape.expand(node);
        }
        shape
    }

    fn expand(&mut self, node: &'a Json) {
        // Resolve each reference once per path segment, including recursive types.
        if self.nodes.iter().any(|seen| std::ptr::eq(*seen, node)) {
            return;
        }
        self.nodes.push(node);
        if let Some(target) = self.reference(node) {
            self.expand(target);
        }
        for keyword in ["allOf", "anyOf", "oneOf"] {
            if let Some(branches) = node[keyword].as_array() {
                for branch in branches {
                    self.expand(branch);
                }
            }
        }
    }

    fn reference(&self, node: &Json) -> Option<&'a Json> {
        node["$ref"]
            .as_str()
            .and_then(|reference| reference.strip_prefix('#'))
            .and_then(|pointer| self.root.pointer(pointer))
    }

    fn declares(&self, path: &[&str]) -> bool {
        let Some((name, rest)) = path.split_first() else {
            return false;
        };
        let fields = self
            .nodes
            .iter()
            .filter_map(|node| node["properties"].get(*name));
        let child = Self::new(self.root, fields);
        !child.nodes.is_empty() && (rest.is_empty() || child.declares(rest))
    }

    fn has_type(node: &Json, kind: &str) -> bool {
        let ty = &node["type"];
        ty == kind
            || ty
                .as_array()
                .is_some_and(|types| types.iter().any(|t| t == kind))
    }

    // When Serde could decode a sequence as a struct, one collection branch
    // must account for the whole sequence, including each tuple position.
    fn matches_array(&self, node: &'a Json, items: &[Value]) -> bool {
        let len = items.len() as u64;
        Self::has_type(node, "array")
            && node["minItems"].as_u64().is_none_or(|min| len >= min)
            && node["maxItems"].as_u64().is_none_or(|max| len <= max)
            && items.iter().enumerate().all(|(index, item)| {
                let schema = node["prefixItems"].get(index).or_else(|| node.get("items"));
                schema.is_none_or(|schema| self.matches_item(schema, item))
            })
    }

    fn matches_item(&self, node: &'a Json, item: &Value) -> bool {
        if let Value::Option(Some(inner)) | Value::Newtype(inner) = item {
            return self.matches_item(node, inner);
        }
        self.matches_branch(node, item, &mut Vec::new())
    }

    // Unlike static path lookup, a collection item must satisfy the parent
    // and a complete alternative. Keep only the fields of matching branches
    // when checking the catch-all map of a flattened struct.
    fn matches_branch(&self, node: &'a Json, item: &Value, matched: &mut Vec<&'a Json>) -> bool {
        if matched.iter().any(|seen| std::ptr::eq(*seen, node)) {
            return true;
        }
        let start = matched.len();
        matched.push(node);
        if let Some(target) = self.reference(node)
            && !self.matches_branch(target, item, matched)
        {
            return false;
        }
        if let Some(branches) = node["allOf"].as_array()
            && !branches
                .iter()
                .all(|b| self.matches_branch(b, item, matched))
        {
            return false;
        }
        for keyword in ["anyOf", "oneOf"] {
            if let Some(branches) = node[keyword].as_array() {
                let parent = matched.len();
                if !branches.iter().any(|branch| {
                    matched.truncate(parent);
                    self.matches_branch(branch, item, matched)
                }) {
                    return false;
                }
            }
        }
        if let Value::Map(fields) = item {
            return self.matches_object(node, fields, &matched[start..]);
        }
        if node.get("type").is_none() {
            return node != false;
        }
        match item {
            Value::Seq(items) => self.matches_array(node, items),
            Value::Bool(_) => Self::has_type(node, "boolean"),
            Value::String(_) | Value::Char(_) => Self::has_type(node, "string"),
            Value::Option(None) | Value::Unit => Self::has_type(node, "null"),
            Value::Bytes(_) => Self::has_type(node, "array"),
            Value::F32(n) => Self::matches_float(node, f64::from(*n)),
            Value::F64(n) => Self::matches_float(node, *n),
            _ => Self::has_type(node, "integer") || Self::has_type(node, "number"),
        }
    }

    // JSON Schema classifies integers by value. Leave the original number
    // intact for the tool's deserializer to enforce its own type and range.
    fn matches_float(node: &Json, n: f64) -> bool {
        Self::has_type(node, "number")
            || (n.is_finite() && n.fract() == 0.0 && Self::has_type(node, "integer"))
    }

    fn matches_object(
        &self,
        node: &'a Json,
        fields: &BTreeMap<Value, Value>,
        matched: &[&Json],
    ) -> bool {
        if node == false || (node.get("type").is_some() && !Self::has_type(node, "object")) {
            return false;
        }
        if let Some(names) = node["required"].as_array()
            && !names.iter().all(|name| {
                name.as_str()
                    .is_some_and(|name| fields.contains_key(&Value::String(name.into())))
            })
        {
            return false;
        }
        fields.iter().all(|(key, value)| {
            let Value::String(name) = key else {
                return false;
            };
            let schema = node["properties"]
                .get(name)
                .or_else(|| node.get("additionalProperties"))
                .or_else(|| {
                    if matched.iter().any(|b| b["properties"].get(name).is_some()) {
                        None
                    } else {
                        node.get("unevaluatedProperties")
                    }
                });
            schema.is_none_or(|schema| self.matches_item(schema, value))
        })
    }

    fn check(&self, input: &Value) -> Result<(), ()> {
        match input {
            Value::Map(fields) => {
                for (key, value) in fields {
                    let Value::String(name) = key else {
                        return Err(());
                    };
                    let schema = self.nodes.iter().filter_map(|node| {
                        node["properties"]
                            .get(name)
                            .or_else(|| node.get("additionalProperties"))
                    });
                    Self::new(self.root, schema).check(value)?;
                }
            }
            Value::Seq(items) => {
                if self.nodes.iter().any(|node| Self::has_type(node, "object"))
                    && !self
                        .nodes
                        .iter()
                        .any(|node| self.matches_array(node, items))
                {
                    return Err(());
                }
                for (index, value) in items.iter().enumerate() {
                    let schema = self.nodes.iter().filter_map(|node| {
                        node["prefixItems"].get(index).or_else(|| node.get("items"))
                    });
                    Self::new(self.root, schema).check(value)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn has_field(mut value: &Value, path: &[&str]) -> bool {
    for name in path {
        while let Value::Option(Some(inner)) | Value::Newtype(inner) = value {
            value = inner;
        }
        let Value::Map(fields) = value else {
            return false;
        };
        let Some(child) = fields.get(&Value::String(name.to_string())) else {
            return false;
        };
        value = child;
    }
    true
}

fn missing() -> Diagnostic {
    Diagnostic::new(
        "config.missing",
        "No configuration file found",
        "Specify a file or initialize one.",
    )
}

fn present(path: &Path) -> Result<bool, Diagnostic> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(inspect_error(path)),
    }
}

fn inspect_error(path: &Path) -> Diagnostic {
    Diagnostic::new(
        "config.inspect",
        "Cannot inspect configuration path",
        "Check the path and directory permissions.",
    )
    .at(Location::File(path.display().to_string()))
}

fn candidate<C: Config>(dir: &Path) -> Result<Option<PathBuf>, Diagnostic> {
    let mut found = Vec::new();
    for &name in C::FILES {
        if present(&dir.join(name))? {
            found.push(name);
        }
    }
    if found.len() > 1 {
        return Err(Diagnostic::new(
            "config.ambiguous",
            format!("Conflicting configuration files: {}", found.join(", ")),
            "Keep one file or select a specific path.",
        )
        .at(Location::File(dir.display().to_string())));
    }
    Ok(found.first().map(|name| dir.join(name)))
}

#[cfg(not(all(feature = "json", feature = "yaml")))]
fn unavailable(file: &Path) -> Diagnostic {
    Diagnostic::new(
        "config.codec",
        "Configuration format disabled",
        "Enable the matching transition codec.",
    )
    .at(Location::File(file.display().to_string()))
}

impl<C: Config> Loader<C> {
    /// Stage in the destination directory. Publication must never replace a
    /// path created by another process, even between discovery and the write.
    pub fn init(&self, target: Option<&Path>) -> Result<PathBuf, Diagnostic> {
        use std::io::Write;
        let target = match target {
            Some(path) => self.cwd.join(path),
            None => self.cwd.join(C::FILES.first().ok_or_else(missing)?),
        };
        let error = || {
            Diagnostic::new(
                "config.init",
                "Cannot create starter configuration",
                "Choose a new TOML path in a writable directory.",
            )
            .at(Location::File(target.display().to_string()))
        };
        let dir = target.parent().ok_or_else(error)?;
        let text = toml::to_string_pretty(&C::starter()).map_err(|_| error())?;
        decode::<C>(&text, Source::Flag, Some(&target), &[])?;
        let mut stage = tempfile::NamedTempFile::new_in(dir).map_err(|_| error())?;
        stage.write_all(text.as_bytes()).map_err(|_| error())?;
        stage.as_file().sync_all().map_err(|_| error())?;
        if let Some(existing) = candidate::<C>(dir)? {
            return Err(Diagnostic::new(
                "config.exists",
                "Configuration already exists",
                "Use the existing file.",
            )
            .at(Location::File(existing.display().to_string())));
        }
        stage.persist_noclobber(&target).map_err(|_| error())?;
        Ok(target)
    }
}

/// Generate the schema from the same type the loader deserializes.
#[cfg(feature = "schema")]
pub fn schema<C: Config>() -> schemars::Schema {
    schemars::schema_for!(C)
}
