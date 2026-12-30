//! Conversion of urlencoded text into JSON values.

use serde_json::{Map, Value};

use crate::{BadRequestException, Result};

/// Decodes urlencoded text into its pairs. Fails like [`urlencoded_to_value`].
pub(crate) fn urlencoded_pairs(text: &[u8]) -> Result<Vec<(String, String)>> {
    Ok(serde_urlencoded::from_bytes(text)
        .map_err(|error| BadRequestException::new(error.to_string()))?)
}

/// Parses urlencoded text into an object of strings. Repeated keys become an array of strings.
/// Fails with `BadRequestException` when the text cannot be decoded.
pub fn urlencoded_to_value(text: &[u8]) -> Result<Value> {
    let mut object = Map::new();
    for (key, value) in urlencoded_pairs(text)? {
        let value = Value::String(value);
        match object.get_mut(&key) {
            None => {
                object.insert(key, value);
            }
            Some(Value::Array(values)) => values.push(value),
            Some(first) => *first = Value::Array(vec![first.take(), value]),
        }
    }
    Ok(Value::Object(object))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Single keys stay strings, repeated keys become an array in order.
    #[test]
    fn repeated_keys_become_an_array() {
        let value = urlencoded_to_value(b"a=1&b=x+y&a=2&a=%C3%A9").unwrap();
        assert_eq!(value, json!({ "a": ["1", "2", "\u{e9}"], "b": "x y" }));
        assert_eq!(urlencoded_to_value(b"").unwrap(), json!({}));
    }
}
