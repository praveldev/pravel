//! DM-X7: two instances of a generic module export the same type.

use pravel::prelude::*;

/// The same type in every instance.
#[injectable]
struct Database;

/// Module with a type parameter that its export does not use.
#[module(providers = [Database], exports = [Database])]
struct DbModule<O: 'static>;

/// Needs one of them.
#[injectable]
struct Service {
    _database: Arc<Database>,
}

/// Imports two instances.
#[module(imports = [DbModule<u8>, DbModule<u16>], providers = [Service])]
struct Root;

/// Never runs.
fn main() {}
