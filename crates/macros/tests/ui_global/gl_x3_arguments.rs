//! GL-X3: arguments, and the attribute twice in each order.

use pravel::prelude::*;

/// Provider. Each module has its own.
#[injectable]
pub struct Database<const N: u8>;

/// Arguments above.
#[global(all)]
#[module(providers = [Database<0>], exports = [Database<0>])]
pub struct A;

/// Arguments below.
#[module(providers = [Database<1>], exports = [Database<1>])]
#[pravel::global(all)]
pub struct B;

/// Twice above.
#[global]
#[global]
#[module(providers = [Database<2>], exports = [Database<2>])]
pub struct C;

/// Twice below.
#[module(providers = [Database<3>], exports = [Database<3>])]
#[global]
#[global]
pub struct D;

/// Above and below.
#[global]
#[module(providers = [Database<4>], exports = [Database<4>])]
#[global]
pub struct E;

/// Never runs.
fn main() {}
