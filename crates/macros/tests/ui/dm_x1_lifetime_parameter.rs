//! DM-X1: a module with a lifetime parameter, also next to other errors.

use pravel::prelude::*;

/// Has a lifetime.
#[module]
struct Borrowing<'a>;

/// Has a lifetime, a field that uses it and fields without names.
#[module]
struct Tuple<'a>(&'a str);

/// Never runs.
fn main() {}
