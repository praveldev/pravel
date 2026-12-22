//! T12: the `?` of a value has an error that is not an exception.

use pravel::prelude::*;

/// Setting.
struct Config;

/// Error that does not implement `std::error::Error`.
struct Missing;

/// Reads the setting.
fn read() -> Result<Config, Missing> {
    Err(Missing)
}

/// Provides the setting.
#[module(providers = [{ provide: Config, use_value: read()? }])]
struct Root;

/// Never runs.
fn main() {}
