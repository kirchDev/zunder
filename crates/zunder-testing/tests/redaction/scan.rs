use serde_json::json;

pub const LABELS: [&str; 3] = ["token", "indexed", "quoted"];
pub type Markers = [String; 3];

pub fn markers(nonce: &str) -> Markers {
    LABELS.map(|label| format!("synthetic-{label}-{nonce}"))
}

pub fn check(
    case: &'static str,
    channel: &'static str,
    bytes: &[u8],
    markers: &Markers,
) -> Result<(), (&'static str, &'static str, &'static str)> {
    for (marker, label) in markers.iter().zip(LABELS) {
        if bytes.windows(marker.len()).any(|w| w == marker.as_bytes()) {
            return Err((case, channel, label));
        }
    }
    // Inspect string tokens before parsing an object can discard duplicate keys.
    // MCP text can itself contain an escaped JSON document.
    let mut rest = bytes;
    while let Some(start) = rest.iter().position(|&b| b == b'"') {
        rest = &rest[start..];
        let mut strings = serde_json::Deserializer::from_slice(rest).into_iter::<String>();
        if let Some(Ok(text)) = strings.next() {
            check(case, channel, text.as_bytes(), markers)?;
            rest = &rest[strings.byte_offset()..];
        } else {
            rest = &rest[1..];
        }
    }
    Ok(())
}

pub fn controls() {
    let markers = markers("control");
    let clean = br#"{"error":{"code":"sample.denied","message":"[redacted]"}}"#;
    check("control", "json", clean, &markers).unwrap();
    let escaped = markers[2].replace('s', "\\u0073");
    let nested = format!(r#"{{"fields":["{escaped}"]}}"#);
    for bytes in [
        nested.as_bytes(),
        json!({"text":nested}).to_string().as_bytes(),
    ] {
        assert_eq!(
            check("control", "json", bytes, &markers),
            Err(("control", "json", "quoted"))
        );
    }
}
