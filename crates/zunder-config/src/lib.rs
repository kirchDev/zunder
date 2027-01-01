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

    /// Whether this value contains map entries that serialization hides.
    /// Return a typed answer if serialization hides both empty and populated
    /// maps, skipped sections supply their own sibling defaults, or decoding
    /// another in-memory value would have side effects.
    /// By default the reporter checks skipped map defaults against empty maps.
    fn has_hidden_map_entries(&self) -> Option<bool> {
        None
    }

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

    /// Identify the selected input without opening it. Editors and migration
    /// previews must apply the same precedence as an ordinary load.
    pub fn discover(&self, flag: Option<&Path>) -> Result<Option<(Source, PathBuf)>, Diagnostic> {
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

    /// Check just this directory, including conflicting names and broken links.
    /// This does not walk upwards or consult the environment.
    pub fn find_in(dir: &Path) -> Result<Option<PathBuf>, Diagnostic> {
        candidate::<C>(dir)
    }

    /// Validate and assess one already decoded snapshot. Callers that need
    /// document order or an exact byte-for-byte backup can keep their source
    /// bytes and avoid reopening a mutable path. Supply the origin returned by
    /// discovery. The tool still determines trust for each value.
    pub fn from_document(
        document: &Json,
        source: Source,
        file: &Path,
    ) -> Result<Loaded<C>, Diagnostic> {
        let error = || invalid(Some(file));
        if source == Source::Default {
            return Err(error());
        }
        let value = C::deserialize(document).map_err(|_| error())?;
        let raw = serde_value::to_value(document).map_err(|_| error())?;
        assess(value, raw, source, Some(file), &[], false).map(|(loaded, _)| loaded)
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
        self.load_selected(flag, parents, false)
            .map(|(loaded, _)| loaded)
    }

    /// Return the same data as [Self::load_with_parents] plus a flag indicating
    /// whether the selection omits any effective keys or explicit input entries.
    /// This observes entries skipped by serialization without reading twice or
    /// asking the tool to assess trust for ignored fields. If a comparison
    /// cannot preserve sibling fields, the report needs a typed answer from
    /// [Config::has_hidden_map_entries] or it returns `config.omissions`.
    pub fn load_for_report(
        &self,
        flag: Option<&Path>,
        parents: &[&[&str]],
    ) -> Result<(Loaded<C>, bool), Diagnostic> {
        self.load_selected(flag, parents, true)
    }

    fn load_selected(
        &self,
        flag: Option<&Path>,
        parents: &[&[&str]],
        report: bool,
    ) -> Result<(Loaded<C>, bool), Diagnostic> {
        match self.discover(flag)? {
            Some((source, path)) => Self::read(source, &path, parents, report),
            None => decode("", Source::Default, None, parents, report),
        }
    }

    pub fn validate(&self, flag: Option<&Path>) -> Result<Loaded<C>, Diagnostic> {
        let (source, path) = self.discover(flag)?.ok_or_else(missing)?;
        Self::read(source, &path, &[], false).map(|(loaded, _)| loaded)
    }

    fn read(
        source: Source,
        path: &Path,
        parents: &[&[&str]],
        report: bool,
    ) -> Result<(Loaded<C>, bool), Diagnostic> {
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
        decode(&text, source, Some(path), parents, report)
    }
}

// Parser errors can contain the entire input, including credentials.
fn invalid(file: Option<&Path>) -> Diagnostic {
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
}

fn decode<C: Config>(
    text: &str,
    source: Source,
    file: Option<&Path>,
    parents: &[&[&str]],
    report: bool,
) -> Result<(Loaded<C>, bool), Diagnostic> {
    let error = || invalid(file);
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
    let value = raw.clone().deserialize_into().map_err(|_| error())?;
    assess(value, raw, source, file, parents, report)
}

fn assess<C: Config>(
    value: C,
    raw: Value,
    source: Source,
    file: Option<&Path>,
    parents: &[&[&str]],
    report: bool,
) -> Result<(Loaded<C>, bool), Diagnostic> {
    let error = || invalid(file);
    let schema = schemars::schema_for!(C);
    let shape = Shape::new(schema.as_value(), [schema.as_value()]);
    if !value.valid() {
        return Err(error());
    }
    let effective = serde_value::to_value(&value).map_err(|_| error())?;
    shape.check(&raw, Some(&effective)).map_err(|_| error())?;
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
        if shape.property(key).is_none() {
            // A runtime map entry may have an origin but is never a static key.
            loaded.origins.remove(&path);
            continue;
        }
        if loaded.origins.contains_key(&path) {
            continue;
        }
        if field(&raw, key).is_some() {
            loaded.record_origin(path, source, file);
        } else {
            loaded.record_origin(path, Source::Default, None);
        }
    }
    if !report {
        return Ok((loaded, false));
    }
    // Serialization can skip an explicitly supplied map that equals its
    // default. Check the original names too, without turning ignored fields
    // into effective values or passing them to the tool's trust callback.
    let omitted = loaded
        .origins
        .keys()
        .any(|path| !path.is_empty() && !parents.iter().any(|key| path.as_slice() == *key))
        || has_unlisted_input(&raw, &mut Vec::new(), parents)
        || loaded
            .value
            .has_hidden_map_entries()
            .or_else(|| shape.hidden_map_entries::<C>(&raw, &effective, &mut Vec::new(), 0))
            .ok_or_else(|| {
                Diagnostic::new(
                    "config.omissions",
                    "Cannot determine whether the report omits configuration entries",
                    "Implement Config::has_hidden_map_entries for this configuration type.",
                )
            })?;
    Ok((loaded, omitted))
}

fn has_unlisted_input<'a>(input: &'a Value, path: &mut Vec<&'a str>, public: &[&[&str]]) -> bool {
    match input {
        Value::Map(fields) => fields.iter().any(|(key, child)| {
            let Value::String(name) = key else {
                return true;
            };
            path.push(name);
            let omitted = !public.iter().any(|key| key.starts_with(path))
                || has_unlisted_input(child, path, public);
            path.pop();
            omitted
        }),
        // Sequence indices are never static schema properties.
        Value::Seq(items) => !items.is_empty(),
        _ => false,
    }
}

// Positional structs and numeric field indices have no named source path.
fn named_fields(input: &Value) -> bool {
    matches!(input, Value::Map(fields) if fields.keys().all(|k| matches!(k, Value::String(_))))
}

// Serde buffers flattened input before decoding it. Follow the input schema
// for every key, including fields hidden by serialization or report settings.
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

    fn property(&self, path: &[&str]) -> Option<Self> {
        let (name, rest) = path.split_first()?;
        let fields = self
            .nodes
            .iter()
            .filter_map(|node| node["properties"].get(*name));
        let child = Self::new(self.root, fields);
        if rest.is_empty() {
            (!child.nodes.is_empty()).then_some(child)
        } else {
            child.property(rest)
        }
    }

    fn is_map(node: &Json) -> bool {
        Self::has_type(node, "object")
            && node
                .get("additionalProperties")
                .is_some_and(|more| more != false)
    }

    // Avoid decoding alternatives for skipped sections without any maps.
    // Reuse expand's reference tracking so recursive schemas stay finite.
    fn declares_map(&self) -> bool {
        let mut reachable = Self {
            root: self.root,
            nodes: self.nodes.clone(),
        };
        let mut index = 0;
        while let Some(&node) = reachable.nodes.get(index) {
            if Self::is_map(node) {
                return true;
            }
            if let Some(fields) = node["properties"].as_object() {
                for child in fields.values() {
                    reachable.expand(child);
                }
            }
            index += 1;
        }
        false
    }

    // A whole section can be skipped along with the map it contains.
    // Follow declared properties irrespective of the keys selected for display.
    fn hidden_map_entries<C: Config>(
        &self,
        raw: &Value,
        effective: &Value,
        path: &mut Vec<&'a str>,
        known_depth: usize,
    ) -> Option<bool> {
        let mut properties = self
            .nodes
            .iter()
            .filter_map(|node| node["properties"].as_object())
            .flat_map(|props| props.keys())
            .peekable();
        let known_depth = match field(effective, path).or_else(|| field(raw, path)) {
            Some(Value::Map(_)) => path.len(),
            Some(_) => return Some(false),
            None => {
                if !self.declares_map() {
                    return Some(false);
                }
                // A synthetic child could make an absent option appear.
                // Rule out null before descending into a skipped section.
                if self.nodes.iter().any(|node| Self::has_type(node, "null"))
                    && !Self::reveals::<C>(raw, effective, path, Value::Unit)?
                {
                    return Some(false);
                }
                if self.nodes.iter().any(|node| Self::is_map(node))
                    && Self::reveals::<C>(raw, effective, path, Value::Map(BTreeMap::new()))?
                {
                    // An empty object also resets declared fields beside a
                    // flattened map. Their defaults alone can reveal the
                    // section, so only a pure map proves an omission here.
                    if properties.peek().is_some() {
                        return None;
                    }
                    return Some(true);
                }
                known_depth
            }
        };
        // A known omission settles the question even if another branch
        // would need a typed answer. Never treat uncertainty as an empty map.
        let mut result = Some(false);
        for name in properties {
            // A recursive schema can describe infinitely many paths.
            // Revisit a property only while the data supports that depth.
            if path[known_depth..]
                .iter()
                .any(|&key| std::ptr::eq(key, name.as_str()))
            {
                continue;
            }
            let Some(child) = self.property(&[name]) else {
                continue;
            };
            path.push(name);
            let omitted = child.hidden_map_entries::<C>(raw, effective, path, known_depth);
            path.pop();
            match omitted {
                Some(true) => return Some(true),
                Some(false) => {}
                None => result = None,
            }
        }
        result
    }

    // Only observe whether the replacement reveals a previously hidden
    // path. Never validate it, assess its trust or return it to the caller.
    fn reveals<C: Config>(
        raw: &Value,
        effective: &Value,
        path: &[&str],
        replacement: Value,
    ) -> Option<bool> {
        let (key, parents) = path.split_last()?;
        let observe = |replacement| {
            let mut input = raw.clone();
            let mut slot = &mut input;
            for (i, &name) in parents.iter().enumerate() {
                slot = object_mut(slot)?
                    .entry(Value::String(name.into()))
                    .or_insert_with(|| {
                        // A visible sibling can be required even when its
                        // enclosing section comes entirely from defaults.
                        field(effective, &parents[..=i])
                            .cloned()
                            .unwrap_or_else(|| Value::Map(BTreeMap::new()))
                    });
            }
            if let Some(value) = replacement {
                object_mut(slot)?.insert(Value::String((*key).into()), value);
            }
            let value = input.deserialize_into::<C>().ok()?;
            serde_value::to_value(value).ok()
        };

        // Constructing a missing section may drop a required sibling or
        // use different defaults. Check that step alone before changing a map.
        if field(raw, parents).is_none()
            && field(effective, parents).is_none()
            && observe(None)? != *effective
        {
            return None;
        }
        let mut output = observe(Some(replacement))?;
        if output == *effective {
            return Some(false);
        }

        // Only a newly visible field or section can establish an omission.
        // Changes to unrelated siblings make the observation inconclusive.
        let mut slot = &mut output;
        for (i, &name) in path.iter().enumerate() {
            let fields = object_mut(slot)?;
            let key = Value::String(name.into());
            if field(effective, &path[..=i]).is_none() {
                fields.remove(&key)?;
                break;
            }
            slot = fields.get_mut(&key)?;
        }
        (output == *effective).then_some(true)
    }

    fn has_type(node: &Json, kind: &str) -> bool {
        let ty = &node["type"];
        ty == kind
            || ty
                .as_array()
                .is_some_and(|types| types.iter().any(|t| t == kind))
    }

    fn accepts_length(&self, len: u64) -> bool {
        self.nodes.iter().any(|node| {
            Self::has_type(node, "array")
                && node["minItems"].as_u64().is_none_or(|min| len >= min)
                && node["maxItems"].as_u64().is_none_or(|max| len <= max)
        })
    }

    fn check(&self, input: &Value, effective: Option<&Value>) -> Result<(), ()> {
        let effective = effective.map(unwrapped);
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
                    let child = match effective {
                        Some(Value::Map(fields)) => fields.get(key),
                        _ => None,
                    };
                    Self::new(self.root, schema).check(value, child)?;
                }
            }
            Value::Seq(items) => {
                // Untagged enums can fall back to a positional struct when a
                // list item fails to deserialize. Use the actual typed result
                // instead of approximating the tool's item deserializer. If
                // serialization hid the chosen branch, a nonempty ambiguous
                // sequence cannot safely be attributed to named fields.
                if self.nodes.iter().any(|node| Self::has_type(node, "object")) {
                    let is_list = matches!(effective, Some(Value::Seq(_) | Value::Bytes(_)));
                    if !self.accepts_length(items.len() as u64) || (!items.is_empty() && !is_list) {
                        return Err(());
                    }
                }
                for (index, value) in items.iter().enumerate() {
                    let schema = self.nodes.iter().filter_map(|node| {
                        node["prefixItems"].get(index).or_else(|| node.get("items"))
                    });
                    let child = match effective {
                        Some(Value::Seq(values)) => values.get(index),
                        _ => None,
                    };
                    Self::new(self.root, schema).check(value, child)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn unwrapped(mut value: &Value) -> &Value {
    while let Value::Option(Some(inner)) | Value::Newtype(inner) = value {
        value = inner;
    }
    value
}

fn object_mut(mut value: &mut Value) -> Option<&mut BTreeMap<Value, Value>> {
    while let Value::Option(Some(inner)) | Value::Newtype(inner) = value {
        value = inner;
    }
    match value {
        Value::Map(fields) => Some(fields),
        _ => None,
    }
}

fn field<'a>(mut value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    for name in path {
        let Value::Map(fields) = unwrapped(value) else {
            return None;
        };
        value = fields.get(&Value::String(name.to_string()))?;
    }
    Some(unwrapped(value))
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
        decode::<C>(&text, Source::Flag, Some(&target), &[], false)?;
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
