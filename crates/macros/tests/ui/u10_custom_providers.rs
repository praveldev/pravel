//! U10: incomplete and contradictory custom providers.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Has one mistake per entry.
#[module(providers = [
    { use_class: Database },
    { provide: Database },
    { provide: Database, use_class: Database, use_value: Database },
    { provide: Database, use_class: Database, inject: [Database] },
    { provide: Database, useClass: Database },
    { provide: Database, use_class: Database, use_class: Database },
])]
struct Root;

/// Never runs.
fn main() {}
