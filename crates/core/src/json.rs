//! JSON as GitHub sends it: any field may be null, which means it is not set.
use serde::de::DeserializeOwned;
use serde_json::Value;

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
