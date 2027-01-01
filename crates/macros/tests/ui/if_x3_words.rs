//! IF-X3: unknown words, a word that is given twice, and one with a value.

use pravel::prelude::*;

/// Unknown, with another mistake.
#[interface(requst, camelCase, request, request)]
pub struct A {
    #[exclude]
    a: u8,
}

/// Twice.
#[interface(camel_case, camel_case, forbid_non_whitelisted, forbid_non_whitelisted)]
pub struct B {
    b: u8,
}

/// With a value.
#[interface(request = true)]
pub struct C {
    c: u8,
}

/// Not a word.
#[interface("camelCase")]
pub struct D {
    d: u8,
}

/// Never runs.
fn main() {}
