//! DM-X2: a module with a const parameter, which another module imports.

use pravel::prelude::*;

/// Has a const parameter.
#[module]
struct Sized<const N: usize>;

/// Has one next to a type parameter.
#[module]
struct Both<T: 'static, const N: usize>;

/// Imports them.
#[module(imports = [Sized<4>, Both<u8, 4>])]
struct Root;

/// Never runs.
fn main() {}
