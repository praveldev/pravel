//! GL-X5: a global module without `exports`. One whose list has a mistake reports only that.

use pravel::prelude::*;

/// Provider.
#[injectable]
pub struct Database;

/// Nothing to share.
#[global]
#[module(providers = [Database])]
pub struct DatabaseModule;

/// The list is there.
#[module(providers = [Database], exports = ["Database"])]
#[global]
pub struct OtherModule;

/// Never runs.
fn main() {}
