//! U31: values where types belong.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Uses strings as tokens.
#[module(
    providers = [
        Clock,
        { provide: "CONFIG", use_value: 1 },
        { provide: u8, use_factory: || async { Ok(1) }, inject: ["PORT"] },
    ],
    exports = ["CONFIG"],
)]
struct Tokens;

/// Lists a number.
#[module(providers = [5])]
struct Number;

/// Lists strings instead of modules and controllers.
#[module(imports = ["cats"], controllers = ["cats"])]
struct Lists;

/// Never runs.
fn main() {}
