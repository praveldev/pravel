//! T12: `use_class` cannot replace a struct by another one.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Replacement, as in a NestJS test.
#[injectable]
struct MockDatabase;

/// Replaces the database.
#[module(providers = [{ provide: Database, use_class: MockDatabase }])]
struct Root;

/// Never runs.
fn main() {}
