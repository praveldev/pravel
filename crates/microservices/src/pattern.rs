//! Message patterns and their normalised text (`MsPattern`, `transformPatternToRoute`).

use std::{
    fmt::Write,
    hash::{Hash, Hasher},
};

use serde_json::Value;

/// What a message is sent to: a text such as `"sum"`, or a JSON value such as `{"cmd": "sum"}` (`MsPattern`).
/// Two patterns are equal when their normalised texts are.
#[derive(Debug, Clone)]
pub struct Pattern {
    value: Value,
    route: String,
}

impl Pattern {
    /// Creates a pattern from a JSON value and computes its route once.
    pub fn new(value: Value) -> Self {
        let route = route_of(&value);
        Self { value, route }
    }

    /// Returns the pattern as it was given.
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Returns the normalised text that identifies the handler (rule MP2).
    pub fn route(&self) -> &str {
        &self.route
    }
}

impl PartialEq for Pattern {
    /// Compares the normalised texts.
    fn eq(&self, other: &Self) -> bool {
        self.route == other.route
    }
}

impl Eq for Pattern {}

impl Hash for Pattern {
    /// Hashes the normalised text, in line with `eq`.
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.route.hash(state);
    }
}

impl From<&str> for Pattern {
    /// Makes a text pattern.
    fn from(value: &str) -> Self {
        Self::new(Value::String(value.to_owned()))
    }
}

impl From<String> for Pattern {
    /// Makes a text pattern.
    fn from(value: String) -> Self {
        Self::new(Value::String(value))
    }
}

impl From<Value> for Pattern {
    /// Makes a pattern from any JSON value.
    fn from(value: Value) -> Self {
        Self::new(value)
    }
}

/// Returns the route of a pattern value (rule MP2): a string as it is, an object as sorted compact text with only
/// `\` and `"` escaped, anything else as its JSON text. The whole route is written into one string, so the cost is
/// linear in its size. Recursion is as deep as the value; values that were parsed from the network are limited to 128
/// levels by the parser.
pub(crate) fn route_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Object(_) => {
            let mut route = String::new();
            push_nested(&mut route, value);
            route
        }
        other => other.to_string(),
    }
}

/// Appends the route of a value found inside an object: strings are quoted, objects are sorted, and arrays are
/// written as objects keyed by their indices, as NestJS does with `Object.keys`.
fn push_nested(out: &mut String, value: &Value) {
    match value {
        Value::String(text) => push_quoted(out, text),
        Value::Object(map) => {
            let mut entries: Vec<(&str, &Value)> =
                map.iter().map(|(key, item)| (key.as_str(), item)).collect();
            entries.sort_unstable_by(|left, right| left.0.cmp(right.0));
            out.push('{');
            for (position, (key, item)) in entries.into_iter().enumerate() {
                if position > 0 {
                    out.push(',');
                }
                push_quoted(out, key);
                out.push(':');
                push_nested(out, item);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('{');
            for (position, index) in indices_in_text_order(items.len()).into_iter().enumerate() {
                if position > 0 {
                    out.push(',');
                }
                // Writing to a `String` cannot fail.
                let _ = write!(out, "\"{index}\":");
                if let Some(item) = items.get(index) {
                    push_nested(out, item);
                }
            }
            out.push('}');
        }
        other => {
            // Writing to a `String` cannot fail.
            let _ = write!(out, "{other}");
        }
    }
}

/// Lists `0..count` in the order of their decimal texts, `0, 1, 10, 11, .., 2, ..`, which is how NestJS sorts the
/// keys of an array written as an object. Takes time linear in `count`.
fn indices_in_text_order(count: usize) -> Vec<usize> {
    let mut order = Vec::with_capacity(count);
    if count == 0 {
        return order;
    }
    order.push(0);
    let last = count.saturating_sub(1);
    let mut current = 1_usize;
    for _ in 1..count {
        order.push(current);
        if current.saturating_mul(10) <= last {
            current = current.saturating_mul(10);
        } else {
            if current >= last {
                current /= 10;
            }
            current = current.saturating_add(1);
            while current.is_multiple_of(10) {
                current /= 10;
            }
        }
    }
    order
}

/// Appends `text` between double quotes, escaping only `\` and `"` with a backslash.
fn push_quoted(out: &mut String, text: &str) {
    out.push('"');
    for character in text.chars() {
        if character == '\\' || character == '"' {
            out.push('\\');
        }
        out.push(character);
    }
    out.push('"');
}

/// Returns the route of the object written in `text`, when `text` starts with `{` after optional white space and
/// parses as a JSON object (rule MP3). NestJS clients send the pattern of an event as normalised text, so a lookup
/// that found nothing by the route itself tries this one. `None` for anything else.
pub(crate) fn object_route_of_text(text: &str) -> Option<String> {
    if !text.trim_start().starts_with('{') {
        return None;
    }
    match serde_json::from_str::<Value>(text) {
        Ok(value @ Value::Object(_)) => Some(route_of(&value)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// MP2-a: routes of text, flat and nested objects, escaped text and a number.
    #[test]
    fn mp2_a_routes_are_normalised() {
        assert_eq!(Pattern::from("sum").route(), "sum");
        assert_eq!(
            Pattern::from(json!({"b": 1, "a": "x"})).route(),
            r#"{"a":"x","b":1}"#
        );
        assert_eq!(
            Pattern::from(json!({"z": {"y": 1, "x": [true, null]}, "a": 2.5})).route(),
            r#"{"a":2.5,"z":{"x":{"0":true,"1":null},"y":1}}"#
        );
        assert_eq!(
            Pattern::from(json!({"k": "a\"b\\c\nd"})).route(),
            "{\"k\":\"a\\\"b\\\\c\nd\"}"
        );
        assert_eq!(Pattern::from(json!({"a\"": 1})).route(), r#"{"a\"":1}"#);
        assert_eq!(Pattern::from(json!(5)).route(), "5");
    }

    /// MP2: the indices of an array are sorted as text, for every length, and nested arrays and objects keep their
    /// own order.
    #[test]
    fn mp2_array_indices_are_sorted_as_text() {
        for count in 0..1500 {
            let mut expected: Vec<String> = (0..count).map(|index| index.to_string()).collect();
            expected.sort_unstable();
            let found: Vec<String> = indices_in_text_order(count)
                .into_iter()
                .map(|index| index.to_string())
                .collect();
            assert_eq!(found, expected, "{count} indices");
        }
        let items: Vec<Value> = (0..12)
            .collect::<Vec<i32>>()
            .into_iter()
            .map(Value::from)
            .collect();
        let route = Pattern::from(json!({"a": items, "b": [[1], {"z": 1, "y": [2]}]}))
            .route()
            .to_owned();
        assert_eq!(
            route,
            r#"{"a":{"0":0,"1":1,"10":10,"11":11,"2":2,"3":3,"4":4,"5":5,"6":6,"7":7,"8":8,"9":9},"b":{"0":{"0":1},"1":{"y":{"0":2},"z":1}}}"#
        );
    }

    /// MP2: equality and hashing follow the route, and the given value is kept.
    #[test]
    fn mp2_equality_is_by_route() {
        let left = Pattern::from(json!({"cmd": "sum", "role": "x"}));
        let right = Pattern::from(json!({"role": "x", "cmd": "sum"}));
        assert_eq!(left, right);
        assert_ne!(left, Pattern::from("sum"));
        assert_eq!(Pattern::from(String::from("5")), Pattern::from(json!(5)));
        assert_eq!(left.value(), &json!({"cmd": "sum", "role": "x"}));
        let mut set = std::collections::HashSet::new();
        set.insert(left);
        assert!(set.contains(&right));
    }

    /// MP3-a and MP3-b: text holding an object gives the route of that object, in either key order.
    #[test]
    fn mp3_text_with_an_object_is_looked_up_by_the_object() {
        let wanted = Pattern::from(json!({"cmd": "sum", "role": "x"}));
        for text in [
            r#"{"role":"x","cmd":"sum"}"#,
            r#"  {"cmd":"sum","role":"x"}"#,
            "{ \"cmd\" : \"sum\", \"role\":\"x\" }",
        ] {
            assert_eq!(object_route_of_text(text).as_deref(), Some(wanted.route()));
        }
    }

    /// MP3-c: text that is not a JSON object gives no second route.
    #[test]
    fn mp3_other_text_gives_nothing() {
        for text in [
            "{not json",
            "sum",
            "",
            "[1]",
            "5",
            "{\"a\":1} trailing",
            " [{}]",
        ] {
            assert_eq!(object_route_of_text(text), None, "{text:?}");
        }
    }
}
