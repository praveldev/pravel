//! IF8: the same thing in an attribute of pravel and in one of serde.

use pravel::prelude::*;

/// Data.
#[interface(camel_case)]
#[serde(rename_all = "lowercase")]
pub struct A {
    a: u8,
}

/// Data.
#[interface]
pub struct B {
    #[exclude]
    #[serde(skip)]
    a: u8,
    #[default]
    #[serde(default)]
    b: u8,
    #[expose(name = "d")]
    #[serde(rename = "e")]
    c: u8,
}

/// Never runs.
fn main() {}
