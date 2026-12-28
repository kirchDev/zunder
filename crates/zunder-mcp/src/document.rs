//! Strict JSON for both sides of the process boundary.
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::fmt;

pub(crate) fn parse(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Document>(bytes).ok().map(|d| d.0)
}

// Value normally keeps only the last occurrence of a key. Reject ambiguous
// IDs, arguments and envelope fields before that information is lost.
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

pub(crate) fn envelope(bytes: &[u8], code: i32) -> Option<Value> {
    let doc = parse(bytes)?;
    if doc.as_object()?.len() != 4 || !doc["command"].is_string() || doc["schemaVersion"] != 1 {
        return None;
    }
    match (code, doc["ok"].as_bool()?) {
        (0 | 1, true) if doc["data"].is_object() => Some(doc),
        (2 | 130, false) if diagnostic(&doc["error"]) => Some(doc),
        _ => None,
    }
}
