//! The crates for data that `pravel` exports, so that an application names neither serde nor serde_json.

#![deny(warnings)]

use pravel::prelude::*;
use pravel::serde::{Deserialize, Serialize};

/// Claims of a token, derived through `pravel::serde` without the crate in the manifest.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(crate = "pravel::serde")]
struct Claims {
    sub: String,
}

/// The same through the path that the code of `#[interface]` names.
#[derive(pravel::__private::serde::Serialize)]
#[serde(crate = "::pravel::__private::serde")]
struct Answer {
    id: i64,
}

/// `json!` and `Value` come from the prelude, and `serde_json` reads what was written.
#[test]
fn an_application_writes_and_reads_json_through_pravel() {
    let claims = Claims { sub: "1".into() };
    let written: Value = pravel::serde_json::to_value(&claims).unwrap();
    assert_eq!(written, json!({ "sub": "1" }));
    let read: Claims = pravel::serde_json::from_value(written).unwrap();
    assert_eq!(read, claims);
    let answer = pravel::serde_json::to_string(&Answer { id: 1 }).unwrap();
    assert_eq!(answer, r#"{"id":1}"#);
}

/// Code that imports `json!` from serde_json itself still compiles beside the prelude.
mod own_import {
    use pravel::prelude::*;
    use pravel::serde_json::json;

    /// Writes a value with the imported macro.
    pub fn value() -> Value {
        json!([1])
    }
}

/// The macro at the root of `pravel` writes the same as the one in the prelude.
#[test]
fn json_at_the_root() {
    assert_eq!(own_import::value(), pravel::json!([1]));
}
