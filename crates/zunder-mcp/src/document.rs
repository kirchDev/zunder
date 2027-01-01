//! Strict JSON for both sides of the process boundary.
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::{
    fmt,
    io::{self, BufReader, Read},
};
use struson::reader::{
    DuplicateNameDetection, JsonReader, JsonStreamReader, ReaderSettings, ValueType,
};

pub(crate) fn parse(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Document>(bytes).ok().map(|d| d.0)
}

// Value normally keeps only the last occurrence of a key. Reject ambiguous
// IDs and arguments before that information is lost.
struct Document(Value);
impl<'de> Deserialize<'de> for Document {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Json)
    }
}
struct Json;
impl<'de> Visitor<'de> for Json {
    type Value = Document;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON without duplicate keys")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Document, A::Error> {
        let mut object = Map::new();
        while let Some((key, value)) = map.next_entry::<String, Document>()? {
            if object.insert(key, value.0).is_some() {
                return Err(de::Error::custom("duplicate key"));
            }
        }
        Ok(Document(Value::Object(object)))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Document, A::Error> {
        let mut list = Vec::new();
        while let Some(value) = seq.next_element::<Document>()? {
            list.push(value.0);
        }
        Ok(Document(Value::Array(list)))
    }
    fn visit_unit<E>(self) -> Result<Document, E> {
        Ok(Document(Value::Null))
    }
    fn visit_str<E>(self, v: &str) -> Result<Document, E> {
        Ok(Document(v.into()))
    }
    fn visit_bool<E>(self, v: bool) -> Result<Document, E> {
        Ok(Document(v.into()))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Document, E> {
        Ok(Document(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Document, E> {
        Ok(Document(v.into()))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Document, E> {
        Ok(Document(v.into()))
    }
}

fn diagnostic(error: &Value) -> bool {
    let Some(fields) = error.as_object() else {
        return false;
    };
    if !["code", "message", "suggestion"]
        .iter()
        .all(|&k| error[k].is_string())
    {
        return false;
    }
    match fields.get("location") {
        None => fields.len() == 3,
        Some(loc) => {
            fields.len() == 4
                && loc.as_object().is_some_and(|o| o.len() == 2)
                && loc["kind"].is_string()
                && loc["value"].is_string()
        }
    }
}

pub(crate) enum Report {
    Complete(Value),
    Incomplete,
}

pub(crate) fn envelope(stdout: impl Read, code: i32) -> Option<Report> {
    envelope_with_budget(stdout, code, crate::result::BUDGET)
}

pub(crate) fn envelope_with_budget(
    stdout: impl Read,
    code: i32,
    mut remaining: usize,
) -> Option<Report> {
    let mut reader = JsonStreamReader::new_custom(
        BufReader::new(stdout),
        ReaderSettings {
            duplicate_name_detection: DuplicateNameDetection::AllNames,
            // The v1 writer can emit finite floats with three-digit exponents.
            // Parse each token with the same round-trip decoder as the client.
            restrict_number_values: false,
            track_path: false,
            max_nesting_depth: Some(127), // Match serde_json's recursion limit.
            ..Default::default()
        },
    );
    let doc = read_value(&mut reader, &mut remaining, true)?;
    reader.consume_trailing_whitespace().ok()?;
    if doc.as_object()?.len() != 4 || !doc["command"].is_string() || doc["schemaVersion"] != 1 {
        return None;
    }
    match (code, doc["ok"].as_bool()?) {
        (0 | 1, true) if doc["data"].is_object() => {}
        (2 | 130, false) if diagnostic(&doc["error"]) => {}
        _ => return None,
    }
    Some(if remaining == 0 {
        Report::Incomplete
    } else {
        Report::Complete(doc)
    })
}

// Each node and decoded string byte costs at least one byte on the wire.
// Keep the envelope, error and location fields for validation even when
// the payload no longer fits. Never present the discarded document.
fn read_value(
    reader: &mut impl JsonReader,
    remaining: &mut usize,
    keep_fields: bool,
) -> Option<Value> {
    *remaining = remaining.saturating_sub(1);
    Some(match reader.peek().ok()? {
        ValueType::Object => {
            reader.begin_object().ok()?;
            let mut object = Map::new();
            while reader.has_next().ok()? {
                if keep_fields && object.len() == 4 {
                    return None;
                }
                let key = reader.next_name_owned().ok()?;
                *remaining = remaining.saturating_sub(key.len());
                let keep_child = keep_fields && matches!(key.as_str(), "error" | "location");
                let value = read_value(reader, remaining, keep_child)?;
                if keep_fields || *remaining > 0 {
                    object.insert(key, value);
                }
            }
            reader.end_object().ok()?;
            Value::Object(object)
        }
        ValueType::Array => {
            reader.begin_array().ok()?;
            let mut list = Vec::new();
            while reader.has_next().ok()? {
                let value = read_value(reader, remaining, false)?;
                if *remaining > 0 {
                    list.push(value);
                }
            }
            reader.end_array().ok()?;
            Value::Array(list)
        }
        ValueType::String => {
            let mut input = reader.next_string_reader().ok()?;
            let mut bytes = Vec::new();
            input
                .by_ref()
                .take(*remaining as u64)
                .read_to_end(&mut bytes)
                .ok()?;
            *remaining -= bytes.len();
            if *remaining == 0 {
                io::copy(&mut input, &mut io::sink()).ok()?;
                return Some(Value::String(String::new()));
            }
            Value::String(String::from_utf8(bytes).ok()?)
        }
        ValueType::Number => serde_json::from_str(reader.next_number_as_str().ok()?).ok()?,
        ValueType::Boolean => Value::Bool(reader.next_bool().ok()?),
        ValueType::Null => {
            reader.next_null().ok()?;
            Value::Null
        }
    })
}
