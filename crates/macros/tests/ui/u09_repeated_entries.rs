//! U9: the same entry twice in each list.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Module without anything.
#[module()]
struct Empty;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {}

/// Repeats entries.
#[module(
    imports = [Empty, Empty],
    controllers = [Cats, Cats],
    providers = [Database, { provide: Database, use_value: Database }],
    exports = [Database, Database],
)]
struct Root;

/// Never runs.
fn main() {}
