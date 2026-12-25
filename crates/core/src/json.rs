//! JSON as GitHub sends it: any field may be null, which means it is not set.
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_json::ser::Formatter;
use std::io::{self, Write};

pub fn decode<T: DeserializeOwned>(data: &[u8]) -> serde_json::Result<T> {
    let mut value: Value = serde_json::from_slice(data)?;
    drop_nulls(&mut value);
    serde_json::from_value(value)
}

pub fn drop_nulls(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            fields.retain(|_, v| !v.is_null());
            fields.values_mut().for_each(drop_nulls);
        }
        Value::Array(items) => items.iter_mut().for_each(drop_nulls),
        _ => {}
    }
}

/// Compact JSON exactly as Go's encoding/json writes it. The audit trail
/// hashes these bytes, so entries written by either version verify in both.
pub fn encode<T: Serialize>(value: &T) -> serde_json::Result<Vec<u8>> {
    let mut out = Vec::new();
    value.serialize(&mut serde_json::Serializer::with_formatter(&mut out, HtmlSafe))?;
    Ok(out)
}

struct HtmlSafe;

impl Formatter for HtmlSafe {
    fn write_string_fragment<W: ?Sized + Write>(&mut self, out: &mut W, text: &str) -> io::Result<()> {
        let mut rest = text;
        while let Some(at) = rest.find(['<', '>', '&', '\u{2028}', '\u{2029}']) {
            let (plain, tail) = rest.split_at(at);
            let special = tail.chars().next().unwrap();
            write!(out, "{plain}\\u{:04x}", special as u32)?;
            rest = &tail[special.len_utf8()..];
        }
        out.write_all(rest.as_bytes())
    }
}

/// Decodes text and refuses fields the type does not have, at any depth.
pub fn decode_strict<T: DeserializeOwned>(mut value: Value) -> anyhow::Result<T> {
    drop_nulls(&mut value);
    let mut unknown = None;
    let decoded = serde_ignored::deserialize(value, |path| {
        unknown.get_or_insert_with(|| path.to_string());
    })?;
    match unknown {
        Some(field) => anyhow::bail!("json: unknown field {field:?}"),
        None => Ok(decoded),
    }
}
