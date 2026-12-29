//! Single-file configuration with tool-defined defaults, validation and trust.

#![forbid(unsafe_code)]

use serde::Serialize;
use serde::de::{DeserializeOwned, Deserializer, IntoDeserializer, Visitor, value};
use serde_value::{DeserializerError, Unexpected, Value};
use std::collections::BTreeMap;
use std::fs;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use zunder_diagnostic::{Diagnostic, Location};

/// Use matching Serde field names for reading and writing. Defaults belong on
/// the type so that omitted fields and the empty document behave identically.
pub trait Config: DeserializeOwned + Serialize {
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
    /// Recover omitted static fields from the Serde input declaration.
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
    let value = C::deserialize(Input(raw.clone())).map_err(|_| error())?;
    if !value.valid() {
        return Err(error());
    }
    let effective = serde_value::to_value(&value).map_err(|_| error())?;
    check_shape::<C>(&raw, &raw, Some(&effective), &mut Vec::new()).map_err(|_| error())?;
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
        if loaded.origin(key).is_some() || !declared::<C>(key, &raw) {
            continue;
        }
        let path = key.iter().map(|name| name.to_string()).collect();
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

enum Segment<'a> {
    Key(&'a Value),
    Index(usize),
}

// Flatten buffers untyped content and replays it without Input. Walk the
// original keys even when skip_serializing_if removes an entire subtree.
fn check_shape<'a, C: Config>(
    root: &Value,
    input: &'a Value,
    mut output: Option<&Value>,
    path: &mut Vec<Segment<'a>>,
) -> Result<(), ()> {
    while let Some(Value::Newtype(inner) | Value::Option(Some(inner))) = output {
        output = Some(inner);
    }
    match input {
        Value::Map(fields) => {
            for (key, child) in fields {
                let Value::String(_) = key else {
                    return Err(());
                };
                let effective = match output {
                    Some(Value::Map(map)) => map.get(key),
                    _ => None,
                };
                path.push(Segment::Key(key));
                check_shape::<C>(root, child, effective, path)?;
                path.pop();
            }
        }
        Value::Seq(items) => {
            let effective = match output {
                Some(Value::Seq(items)) => Some(items),
                Some(Value::Map(_)) => return Err(()),
                _ => None,
            };
            if effective.is_none() && positional_struct::<C>(root, path)? {
                return Err(());
            }
            for (index, child) in items.iter().enumerate() {
                path.push(Segment::Index(index));
                check_shape::<C>(root, child, effective.and_then(|v| v.get(index)), path)?;
                path.pop();
            }
        }
        _ => {}
    }
    Ok(())
}

// A sequence rejects a map before reading any element. A positional
// struct also accepts a map and decodes field zero with its declared type.
fn positional_struct<C: Config>(root: &Value, path: &[Segment<'_>]) -> Result<bool, ()> {
    let mut probe = root.clone();
    let mut section = &mut probe;
    for segment in path {
        section = match (section, segment) {
            (Value::Map(fields), Segment::Key(key)) => fields.get_mut(key).ok_or(())?,
            (Value::Seq(items), Segment::Index(index)) => items.get_mut(*index).ok_or(())?,
            _ => return Err(()),
        };
    }
    *section = Value::Map(BTreeMap::from([(Value::U64(0), marker())]));
    Ok(rejects_marker(C::deserialize(probe).err().as_ref()))
}

// Check the input when Serde requests a struct. A later serialization
// can omit the whole section, including explicitly supplied zeroes.
struct Input(Value);

impl<'de> IntoDeserializer<'de, DeserializerError> for Input {
    type Deserializer = Self;
    fn into_deserializer(self) -> Self {
        self
    }
}

impl<'de> Deserializer<'de> for Input {
    type Error = DeserializerError;

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        _: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.deserialize_map(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        if !named_fields(&self.0) {
            return Err(serde::de::Error::custom("expected named fields"));
        }
        self.deserialize_any(visitor)
    }

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Map(fields) => visitor.visit_map(value::MapDeserializer::new(
                fields.into_iter().map(|(key, value)| (key, Input(value))),
            )),
            Value::Seq(items) => {
                visitor.visit_seq(value::SeqDeserializer::new(items.into_iter().map(Input)))
            }
            other => other.deserialize_any(visitor),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        match self.0 {
            Value::Unit | Value::Option(_) => self.0.deserialize_option(visitor),
            _ => visitor.visit_some(self),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        self.0.deserialize_enum(name, variants, visitor)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct identifier ignored_any
    }
}

enum Field {
    Unknown,
    Named,
    Buffered(usize),
}

fn declared<C: Config>(path: &[&str], raw: &Value) -> bool {
    let mut field = Field::Unknown;
    let _ = C::deserialize(FieldPath {
        path,
        field: &mut field,
    });
    match field {
        Field::Named => true,
        Field::Unknown => false,
        // Flatten can buffer a whole subtree. Prove each remaining segment
        // separately so a typed map value cannot declare its dynamic key.
        Field::Buffered(remaining) => (path.len() - remaining..=path.len())
            .all(|len| buffered_field::<C>(&path[..len], raw).unwrap_or(false)),
    }
}

// Serde buffers both ignored names and flattened fields. Compare a typed
// rejection at the requested name with the same marker under another name.
fn buffered_field<C: Config>(path: &[&str], raw: &Value) -> Option<bool> {
    let (&name, parents) = path.split_last()?;
    let rejects = |key: &str, guard_map: bool| {
        let mut input = raw.clone();
        let fields = section_mut(&mut input, parents)?;
        // Only the probe bypasses Input's named-field check. This index
        // sorts before string keys and survives Serde buffering. A flattened
        // struct skips it, but a string map must reject it before any value.
        if guard_map && fields.insert(Value::U64(u64::MAX), Value::Unit).is_some() {
            return None;
        }
        fields.insert(Value::String(key.to_owned()), marker());
        Some(rejects_marker(probe_error::<C>(input, parents).as_ref()))
    };
    let control = format!("{name}\0");
    if !rejects(name, false)? {
        return Some(false);
    }
    Some(!rejects(&control, false)? || (rejects(name, true)? && !rejects(&control, true)?))
}

// A newtype field can unwrap the outer marker before its inner type sees
// the character. Neither marker occurs in a file.
fn marker() -> Value {
    Value::Newtype(Box::new(Value::Char(char::default())))
}

fn rejects_marker(error: Option<&DeserializerError>) -> bool {
    matches!(
        error,
        Some(DeserializerError::InvalidType(
            Unexpected::NewtypeStruct | Unexpected::Char(_),
            _
        ))
    )
}

fn section_mut<'a>(
    mut value: &'a mut Value,
    path: &[&str],
) -> Option<&'a mut BTreeMap<Value, Value>> {
    for name in path {
        let Value::Map(fields) = value else {
            return None;
        };
        value = fields
            .entry(Value::String(name.to_string()))
            .or_insert(Value::Unit);
        if matches!(value, Value::Unit | Value::Option(None)) {
            *value = Value::Map(BTreeMap::new());
        }
    }
    match value {
        Value::Map(fields) => Some(fields),
        _ => None,
    }
}

// Serde checks required siblings before replaying flattened fields. Complete
// only the synthetic sections, and only for names the type reports missing.
// A stand-in is useful only if decoding advances to a different field.
fn probe_error<C: Config>(mut input: Value, parents: &[&str]) -> Option<DeserializerError> {
    let mut error = C::deserialize(input.clone()).err();
    if !matches!(error, Some(DeserializerError::MissingField(_))) {
        return error;
    }
    let mut sections: Vec<_> = (1..=parents.len()).map(|n| parents[..n].to_vec()).collect();
    'missing: while let Some(DeserializerError::MissingField(name)) = error {
        let key = Value::String(name.to_owned());
        for path in sections.iter().rev() {
            if section_mut(&mut input, path)?.contains_key(&key) {
                continue;
            }
            for value in [
                Value::String("x".into()),
                Value::U64(1),
                Value::Bool(false),
                Value::Seq(Vec::new()),
                Value::Unit,
                Value::Map(BTreeMap::new()),
            ] {
                let nested = matches!(value, Value::Map(_));
                section_mut(&mut input, path)?.insert(key.clone(), value);
                error = C::deserialize(input.clone()).err();
                if let Some(DeserializerError::UnknownVariant(_, [variant, ..])) = error {
                    section_mut(&mut input, path)?
                        .insert(key.clone(), Value::String(variant.to_string()));
                    error = C::deserialize(input.clone()).err();
                }
                if let Some(DeserializerError::MissingField(next)) = error {
                    if next == name {
                        break;
                    }
                    if nested && !path.contains(&name) {
                        let mut child = path.clone();
                        child.push(name);
                        sections.push(child);
                    }
                    continue 'missing;
                }
                if error.is_none() || rejects_marker(error.as_ref()) {
                    return error;
                }
            }
            section_mut(&mut input, path)?.remove(&key);
        }
        return None;
    }
    error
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

// A struct with a flattened sibling requests a map, but still decodes
// its named fields as identifiers. A dynamic string key is not a field.
struct FieldName<'a>(&'a str);

impl<'de> IntoDeserializer<'de, value::Error> for FieldName<'_> {
    type Deserializer = Self;
    fn into_deserializer(self) -> Self {
        self
    }
}

impl<'de> Deserializer<'de> for FieldName<'_> {
    type Error = value::Error;

    fn deserialize_identifier<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        visitor.visit_str(self.0)
    }

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
        Err(serde::de::Error::custom("expected a field identifier"))
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf unit unit_struct seq tuple tuple_struct map enum ignored_any
        option newtype_struct struct
    }
}

struct FieldPath<'a> {
    path: &'a [&'a str],
    field: &'a mut Field,
}

impl<'de> IntoDeserializer<'de, value::Error> for FieldPath<'_> {
    type Deserializer = Self;
    fn into_deserializer(self) -> Self {
        self
    }
}

// Even with flatten, directly named fields still request a typed value.
macro_rules! typed_leaves {
    ($($method:ident $(($($arg:ty),+))?),+ $(,)?) => {
        $(
            fn $method<V: Visitor<'de>>(
                self, $($(_: $arg,)+)? visitor: V,
            ) -> Result<V::Value, Self::Error> {
                if self.path.is_empty() {
                    *self.field = Field::Named;
                }
                self.deserialize_any(visitor)
            }
        )+
    };
}

impl<'de> Deserializer<'de> for FieldPath<'_> {
    type Error = value::Error;

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        match self.path {
            [] => *self.field = Field::Named,
            [name, ..] if !fields.contains(name) => {}
            [_] => *self.field = Field::Named,
            _ => return self.deserialize_map(visitor),
        }
        self.deserialize_any(visitor)
    }

    fn deserialize_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        if let Some((&name, rest)) = self.path.split_first() {
            let child = FieldPath {
                path: rest,
                field: self.field,
            };
            return visitor.visit_map(value::MapDeserializer::new(std::iter::once((
                FieldName(name),
                child,
            ))));
        }
        *self.field = Field::Named;
        self.deserialize_any(visitor)
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
        if self.path.is_empty() {
            *self.field = Field::Named;
            return self.deserialize_any(visitor);
        }
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        visitor: V,
    ) -> Result<V::Value, Self::Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
        if matches!(self.field, Field::Unknown) {
            *self.field = Field::Buffered(self.path.len());
        }
        Err(serde::de::Error::custom("end of field path"))
    }

    typed_leaves! {
        deserialize_bool, deserialize_i8, deserialize_i16, deserialize_i32, deserialize_i64,
        deserialize_i128, deserialize_u8, deserialize_u16, deserialize_u32, deserialize_u64,
        deserialize_u128, deserialize_f32, deserialize_f64, deserialize_char, deserialize_str,
        deserialize_string, deserialize_bytes, deserialize_byte_buf, deserialize_unit,
        deserialize_unit_struct(&'static str), deserialize_seq, deserialize_tuple(usize),
        deserialize_tuple_struct(&'static str, usize),
        deserialize_enum(&'static str, &'static [&'static str]),
    }

    serde::forward_to_deserialize_any! { identifier ignored_any }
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
pub fn schema<C: Config + schemars::JsonSchema>() -> schemars::Schema {
    schemars::schema_for!(C)
}
